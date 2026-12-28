use crate::{
    storage::{self, Channel},
    windows::dpapi,
};
use anyhow::{Context, Result, bail, ensure};
use grammers_client::{
    Client, SignInError,
    client::{LoginToken, PasswordToken},
    message::InputMessage,
};
use grammers_mtsender::{ConnectionParams, SenderPool};
use grammers_session::{
    Session, SessionData,
    storages::MemorySession,
    types::{DcOption, PeerAuth, PeerId, PeerRef},
};
use grammers_tl_types as tl;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use zeroize::Zeroizing;

const ABOUT: &str = "FerrumDrive personal vault. Encrypted storage records.";
const TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Serialize, Deserialize)]
struct SavedSession {
    api_id: i32,
    home: i32,
    datacenters: Vec<DcOption>,
}

pub struct Telegram {
    client: Client,
    session: Arc<MemorySession>,
    api_id: i32,
    path: PathBuf,
    session_write: std::sync::Mutex<()>,
    runner: tokio::task::JoinHandle<()>,
    login: Option<LoginToken>,
    password: Option<PasswordToken>,
    pub owner: Option<i64>,
}

impl Drop for Telegram {
    fn drop(&mut self) {
        self.runner.abort();
    }
}

impl Telegram {
    pub async fn new(path: &Path, api_id: Option<i32>) -> Result<Self> {
        let mut session = SessionData::default();
        let api_id = match api_id {
            Some(api_id) => api_id,
            None => {
                let bytes = storage::read_limited(path, 1024 * 1024)
                    .context("No saved Telegram session is available")?;
                let mut saved: SavedSession = serde_json::from_slice(&dpapi(&bytes, false)?)?;
                session.home_dc = saved.home;
                for option in saved.datacenters.drain(..) {
                    session.dc_options.insert(option.id, option);
                }
                saved.api_id
            }
        };
        ensure!(api_id > 0, "Enter a valid Telegram API ID");
        let session = Arc::new(MemorySession::from(session));
        let config = ConnectionParams {
            device_model: "FerrumDrive".into(),
            system_version: "Windows".into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            lang_code: "en".into(),
            system_lang_code: "en".into(),
            ..Default::default()
        };
        let pool = SenderPool::with_configuration(Arc::clone(&session), api_id, config);
        let runner = tokio::spawn(pool.runner.run());
        Ok(Self {
            client: Client::new(pool.handle),
            session,
            api_id,
            path: path.to_owned(),
            session_write: std::sync::Mutex::new(()),
            runner,
            login: None,
            password: None,
            owner: None,
        })
    }

    async fn save(&self) -> Result<()> {
        let _guard = self.session_write.lock().unwrap();
        let mut datacenters = Vec::new();
        for id in 1..=100 {
            if let Some(option) = self.session.dc_option(id)? {
                datacenters.push(option);
            }
        }
        let saved = SavedSession {
            api_id: self.api_id,
            home: self.session.home_dc_id()?,
            datacenters,
        };
        let bytes = Zeroizing::new(serde_json::to_vec(&saved)?);
        storage::atomic(&self.path, &dpapi(&bytes, true)?, true)
    }

    pub async fn connect(&mut self) -> Result<()> {
        let user = tokio::time::timeout(TIMEOUT, self.client.get_me())
            .await?
            .map_err(|_| {
                anyhow::anyhow!(
                    "Telegram could not restore the session. Sign in again if it was revoked."
                )
            })?;
        self.owner = user.id().bare_id();
        ensure!(self.owner.is_some(), "Telegram returned no account ID");
        self.save().await
    }

    pub async fn request_code(&mut self, phone: &str, hash: &str) -> Result<()> {
        ensure!(
            phone.starts_with('+')
                && phone.len() >= 8
                && phone.len() <= 16
                && phone[1..].bytes().all(|b| b.is_ascii_digit()),
            "Use international phone format such as +12025550123"
        );
        ensure!(
            hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "Enter your Telegram API hash"
        );
        self.login = Some(tokio::time::timeout(TIMEOUT, self.client.request_login_code(phone, hash)).await?
            .map_err(|_| anyhow::anyhow!("Telegram could not send a code. Check the app credentials and phone, or retry later."))?);
        Ok(())
    }

    pub async fn code(&mut self, code: &str) -> Result<bool> {
        let token = self
            .login
            .as_ref()
            .context("Request a Telegram code first")?;
        match tokio::time::timeout(TIMEOUT, self.client.sign_in(token, code)).await? {
            Ok(user) => {
                self.owner = user.id().bare_id();
                self.login = None;
                self.save().await?;
                Ok(true)
            }
            Err(SignInError::PasswordRequired(password)) => {
                self.password = Some(password);
                self.login = None;
                Ok(false)
            }
            Err(_) => bail!("Telegram rejected the code. Check it or request a new code."),
        }
    }

    pub async fn password(&mut self, value: &str) -> Result<()> {
        let token = self
            .password
            .take()
            .context("Start Telegram sign-in again")?;
        let user = tokio::time::timeout(TIMEOUT, self.client.check_password(token, value))
            .await?
            .map_err(|_| {
                anyhow::anyhow!("Telegram rejected the password. Restart sign-in to try again.")
            })?;
        self.owner = user.id().bare_id();
        self.save().await
    }

    fn peer(&self, channel: &Channel) -> Result<PeerRef> {
        ensure!(
            self.owner == Some(channel.owner),
            "Sign in to the Telegram account that owns this vault"
        );
        Ok(PeerRef {
            id: PeerId::channel(channel.id).context("Invalid dedicated channel ID")?,
            auth: PeerAuth::from_hash(channel.hash),
        })
    }

    pub async fn create_channel(&self) -> Result<Channel> {
        use tl::{
            enums::{Chat, Updates},
            functions::channels::CreateChannel,
        };
        let owner = self.owner.context("Sign in to Telegram first")?;
        let result = tokio::time::timeout(
            TIMEOUT,
            self.client.invoke(&CreateChannel {
                broadcast: true,
                megagroup: false,
                for_import: false,
                forum: false,
                title: "FerrumDrive Vault".into(),
                about: ABOUT.into(),
                geo_point: None,
                address: None,
                ttl_period: None,
            }),
        )
        .await?
        .map_err(|_| {
            anyhow::anyhow!(
                "Channel creation could not be confirmed. Check Telegram before trying again."
            )
        })?;
        let chats = match result {
            Updates::Updates(result) => result.chats,
            Updates::Combined(result) => result.chats,
            _ => bail!("Telegram did not return the new channel"),
        };
        let channel = chats
            .into_iter()
            .find_map(|chat| match chat {
                Chat::Channel(channel)
                    if channel.creator && channel.broadcast && channel.username.is_none() =>
                {
                    Some(channel)
                }
                _ => None,
            })
            .context("No newly created private channel was returned")?;
        Ok(Channel {
            owner,
            id: channel.id,
            hash: channel.access_hash.context("No channel access hash")?,
        })
    }

    pub async fn verify_channel(&self, channel: &Channel) -> Result<()> {
        use tl::{
            enums::{Chat, ChatFull, messages},
            functions::channels::GetFullChannel,
        };
        let peer = self.peer(channel)?;
        let messages::ChatFull::Full(result) = tokio::time::timeout(
            TIMEOUT,
            self.client.invoke(&GetFullChannel {
                channel: peer.into(),
            }),
        )
        .await?
        .map_err(|_| anyhow::anyhow!("Cannot validate the dedicated Telegram channel"))?;
        let present = result.chats.iter().any(|chat| matches!(chat,
            Chat::Channel(chat) if chat.id == channel.id && chat.creator && chat.broadcast
                && !chat.left && !chat.min && chat.username.is_none() && !chat.has_link
                && !chat.usernames.as_ref().is_some_and(|names| names.iter().any(|name| matches!(name, tl::enums::Username::Username(n) if n.active)))));
        let ChatFull::ChannelFull(full) = result.full_chat else {
            bail!("Telegram returned an invalid channel")
        };
        ensure!(
            present
                && full.id == channel.id
                && full.about == ABOUT
                && full.participants_count == Some(1)
                && full.linked_chat_id.is_none()
                && full.ttl_period.unwrap_or(0) == 0,
            "The vault channel must stay private with one member, no linked chat and no auto-delete"
        );
        self.save().await
    }

    /// Refresh the exact saved channel capability after a new account session.
    /// CheckChatInvite has no join side effect and accepts the result only for an existing member.
    pub async fn refresh_channel(&self, channel: &Channel, invite: &str) -> Result<Channel> {
        use tl::{
            enums::{Chat, ChatInvite},
            functions::messages::CheckChatInvite,
        };
        self.peer(channel)?;
        let hash = invite
            .strip_prefix("https://t.me/+")
            .context("Use a private t.me/+ invite link")?;
        ensure!(
            (8..=128).contains(&hash.len())
                && hash
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'),
            "Invalid Telegram invite link"
        );
        let response = tokio::time::timeout(
            TIMEOUT,
            self.client.invoke(&CheckChatInvite { hash: hash.into() }),
        )
        .await?
        .map_err(|_| anyhow::anyhow!("Telegram could not check this invite"))?;
        let ChatInvite::Already(already) = response else {
            bail!("Sign in as the owner of the existing vault channel")
        };
        let Chat::Channel(chat) = already.chat else {
            bail!("Invite does not reference the vault channel")
        };
        ensure!(
            chat.id == channel.id && chat.creator,
            "Invite does not reference the saved vault channel"
        );
        let refreshed = Channel {
            hash: chat.access_hash.context("No channel access hash")?,
            ..channel.clone()
        };
        self.verify_channel(&refreshed).await?;
        Ok(refreshed)
    }

    pub async fn upload(&self, channel: &Channel, ciphertext: &[u8], record: &str) -> Result<i32> {
        let peer = self.peer(channel)?;
        let mut stream = ciphertext;
        let operation = async {
            let file = self
                .client
                .upload_stream(&mut stream, ciphertext.len(), format!("{record}.fdc"))
                .await
                .map_err(|_| anyhow::anyhow!("Telegram upload interrupted"))?;
            let sent = self
                .client
                .send_message(peer, InputMessage::new().text(record).document(file))
                .await
                .map_err(|_| anyhow::anyhow!("Telegram did not confirm posting this chunk"))?;
            Ok::<_, anyhow::Error>(sent.id())
        };
        tokio::time::timeout(TIMEOUT, operation).await?
    }

    pub async fn download(&self, channel: &Channel, message: i32, max: usize) -> Result<Vec<u8>> {
        let peer = self.peer(channel)?;
        let operation = async {
            let messages = self
                .client
                .get_messages_by_id(peer, &[message])
                .await
                .map_err(|_| {
                    anyhow::anyhow!("Telegram could not retrieve the encrypted message")
                })?;
            let message = messages
                .into_iter()
                .next()
                .flatten()
                .context("Telegram no longer has this message")?;
            let media = message
                .media()
                .context("Telegram message has no encrypted chunk")?;
            let mut download = self.client.iter_download(&media);
            let mut bytes = Vec::new();
            while let Some(chunk) = download
                .next()
                .await
                .map_err(|_| anyhow::anyhow!("Telegram download interrupted"))?
            {
                ensure!(
                    bytes.len() + chunk.len() <= max,
                    "Telegram returned an oversized chunk"
                );
                bytes.extend_from_slice(&chunk);
            }
            ensure!(bytes.len() == max, "Telegram returned an incomplete chunk");
            Ok(bytes)
        };
        tokio::time::timeout(TIMEOUT, operation).await?
    }
}
