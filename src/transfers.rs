use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::sync::watch;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Preparing,
    Receiving,
    Transferring,
    Verifying,
    Finalizing,
    Pausing,
    Paused,
    Cancelling,
    Cancelled,
    Failed,
    Complete,
}
impl Phase {
    fn terminal(self) -> bool {
        matches!(self, Self::Cancelled | Self::Failed | Self::Complete)
    }
}
#[derive(Clone, Copy, Eq, PartialEq)]
enum Control {
    Run,
    Pause,
    Cancel,
}
#[derive(Clone, Serialize)]
pub struct TransferRow {
    id: String,
    name: String,
    direction: &'static str,
    origin: &'static str,
    done: u64,
    total: Option<u64>,
    bytes_per_second: u64,
    pub phase: Phase,
    detail: Option<String>,
    needs_size: bool,
    #[serde(skip)]
    ended: Option<Instant>,
}
struct Record {
    key: String,
    row: Mutex<TransferRow>,
    control: watch::Sender<Control>,
    size: watch::Sender<Option<u64>>,
}
#[derive(Clone, Default)]
pub struct Transfers(Arc<Mutex<VecDeque<Arc<Record>>>>);
impl Transfers {
    pub fn cancelled_recently(&self, key: &str) -> bool {
        self.0.lock().unwrap().iter().any(|record| {
            let row = record.row.lock().unwrap();
            record.key.starts_with(key)
                && (row.phase == Phase::Cancelling
                    || (row.phase == Phase::Cancelled
                        && row.ended.is_some_and(|ended| ended.elapsed().as_secs() < 4)))
        })
    }
    pub fn stop_explorer(&self) {
        let records = self.0.lock().unwrap();
        for record in records.iter() {
            let mut row = record.row.lock().unwrap();
            if row.origin == "explorer" && !row.phase.terminal() && row.phase != Phase::Finalizing {
                record.control.send_replace(Control::Cancel);
                row.phase = Phase::Cancelling;
                row.bytes_per_second = 0;
            }
        }
    }
    pub fn active(&self, origin: Option<&str>) -> bool {
        self.0.lock().unwrap().iter().any(|record| {
            let row = record.row.lock().unwrap();
            !row.phase.terminal() && origin.is_none_or(|origin| origin == row.origin)
        })
    }
    pub fn list(&self) -> Vec<TransferRow> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.row.lock().unwrap().clone())
            .collect()
    }
    pub fn start(
        &self,
        key: String,
        name: String,
        direction: &'static str,
        origin: &'static str,
        total: Option<u64>,
    ) -> Result<Job> {
        let mut records = self.0.lock().unwrap();
        ensure!(
            !records
                .iter()
                .any(|r| r.key == key && !r.row.lock().unwrap().phase.terminal()),
            "A transfer already owns this file"
        );
        if records.len() >= 80 {
            records.retain(|r| !r.row.lock().unwrap().phase.terminal());
        }
        ensure!(records.len() < 80, "Too many active transfers");
        let row = TransferRow {
            id: crate::storage::hex(&crate::storage::random::<16>()?),
            name,
            direction,
            origin,
            done: 0,
            total,
            bytes_per_second: 0,
            phase: Phase::Preparing,
            detail: None,
            needs_size: false,
            ended: None,
        };
        let (control, _) = watch::channel(Control::Run);
        let record = Arc::new(Record {
            key,
            row: Mutex::new(row),
            control,
            size: watch::channel(None).0,
        });
        records.push_front(record.clone());
        Ok(Job {
            record,
            tick: Instant::now(),
        })
    }
    pub fn confirm_size(&self, id: &str, size: u64) -> Result<()> {
        let record = self
            .0
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.row.lock().unwrap().id == id)
            .cloned()
            .context("Transfer no longer exists")?;
        let row = record.row.lock().unwrap();
        ensure!(
            row.needs_size && !row.phase.terminal() && *record.control.borrow() != Control::Cancel,
            "This transfer is no longer waiting for a source size"
        );
        record.size.send_replace(Some(size));
        Ok(())
    }
    pub fn action(&self, id: &str, action: &str, confirmed: bool) -> Result<()> {
        let record = self
            .0
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.row.lock().unwrap().id == id)
            .cloned()
            .context("Transfer no longer exists")?;
        let mut row = record.row.lock().unwrap();
        let current = *record.control.borrow();
        ensure!(
            !row.phase.terminal() && row.phase != Phase::Finalizing && current != Control::Cancel,
            "This transfer has already ended"
        );
        match action {
            "pause" if current == Control::Run => {
                record.control.send_replace(Control::Pause);
                row.phase = Phase::Pausing;
                row.bytes_per_second = 0;
            }
            "resume" if current == Control::Pause => {
                record.control.send_replace(Control::Run);
                row.phase = Phase::Preparing;
            }
            "cancel" if confirmed => {
                record.control.send_replace(Control::Cancel);
                row.phase = Phase::Cancelling;
                row.bytes_per_second = 0;
            }
            _ => bail!("This transfer cannot perform that action"),
        }
        Ok(())
    }
}

pub struct Job {
    record: Arc<Record>,
    tick: Instant,
}
impl Job {
    pub fn id(&self) -> String {
        self.record.row.lock().unwrap().id.clone()
    }
    pub async fn confirm_received_size(&self, received: u64) -> Result<()> {
        let mut signal = self.record.size.subscribe();
        {
            let mut row = self.record.row.lock().unwrap();
            row.needs_size = true;
            row.bytes_per_second = 0;
        }
        let result = self
            .run(async {
                let size = tokio::time::timeout(std::time::Duration::from_secs(90), async {
                    loop {
                        if let Some(size) = *signal.borrow_and_update() {
                            return size;
                        }
                        let _ = signal.changed().await;
                    }
                })
                .await
                .context("Explorer source size was not confirmed in time")?;
                ensure!(
                    size == received,
                    "Explorer sent a different number of bytes than the source size"
                );
                Ok(())
            })
            .await;
        self.record.row.lock().unwrap().needs_size = false;
        result
    }
    pub fn total(&self, total: u64) {
        self.record.row.lock().unwrap().total = Some(total);
    }
    pub fn cancelled(&self) -> bool {
        *self.record.control.borrow() == Control::Cancel
    }
    pub async fn gate(&mut self, phase: Phase) -> Result<()> {
        let mut signal = self.record.control.subscribe();
        loop {
            {
                let mut row = self.record.row.lock().unwrap();
                match *signal.borrow_and_update() {
                    Control::Cancel => bail!("Transfer cancelled"),
                    Control::Run => {
                        if row.phase != phase {
                            self.tick = Instant::now();
                        }
                        row.phase = phase;
                        return Ok(());
                    }
                    Control::Pause => {
                        row.phase = Phase::Paused;
                        row.bytes_per_second = 0;
                    }
                }
            }
            let _ = signal.changed().await;
        }
    }
    /// Stop waiting immediately on Cancel. Pause takes effect at the next checkpoint.
    pub async fn run<T>(&self, operation: impl Future<Output = Result<T>>) -> Result<T> {
        let mut signal = self.record.control.subscribe();
        let cancelled = async move {
            loop {
                if *signal.borrow_and_update() == Control::Cancel {
                    return;
                }
                let _ = signal.changed().await;
            }
        };
        tokio::select! { biased;
            _ = cancelled => bail!("Transfer cancelled"),
            result = operation => result,
        }
    }
    pub fn progress(&mut self, done: u64) {
        let mut row = self.record.row.lock().unwrap();
        if *self.record.control.borrow() == Control::Run {
            let elapsed = self.tick.elapsed().as_secs_f64().max(0.001);
            row.bytes_per_second = (done.saturating_sub(row.done) as f64 / elapsed) as u64;
        }
        self.tick = Instant::now();
        row.done = done;
    }
    pub fn try_commit(&self, action: impl FnOnce() -> Result<()>) -> Result<bool> {
        let mut row = self.record.row.lock().unwrap();
        let control = *self.record.control.borrow();
        match control {
            Control::Pause => Ok(false),
            Control::Cancel => bail!("Transfer cancelled"),
            Control::Run => {
                row.phase = Phase::Finalizing;
                drop(row);
                let result = action();
                let mut row = self.record.row.lock().unwrap();
                if result.is_err() {
                    row.phase = Phase::Verifying;
                }
                result?;
                row.phase = Phase::Complete;
                row.ended = Some(Instant::now());
                if let Some(total) = row.total {
                    row.done = total;
                }
                row.bytes_per_second = 0;
                Ok(true)
            }
        }
    }
    pub async fn commit(&mut self, action: impl FnOnce() -> Result<()>) -> Result<()> {
        let mut action = Some(action);
        loop {
            self.gate(Phase::Verifying).await?;
            if self.try_commit(|| action.take().expect("commit runs once")())? {
                return Ok(());
            }
        }
    }
    pub fn finish_error(&self, error: &anyhow::Error) {
        let mut row = self.record.row.lock().unwrap();
        if row.phase.terminal() {
            return;
        }
        row.phase = if self.cancelled() {
            Phase::Cancelled
        } else {
            Phase::Failed
        };
        row.ended = Some(Instant::now());
        row.detail = Some(format!("{error:#}"));
        row.bytes_per_second = 0;
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.finish_error(&anyhow::anyhow!(if self.cancelled() {
            "Transfer cancelled"
        } else {
            "Transfer connection closed"
        }));
    }
}
