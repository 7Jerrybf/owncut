//! 長時間工作的進度回報與取消。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

type Listener = Arc<dyn Fn(f32, &str) + Send + Sync>;

#[derive(Clone, Default)]
pub struct Task {
    state: Arc<Mutex<(f32, String)>>,
    cancel: Arc<AtomicBool>,
    listener: Option<Listener>,
}

impl Task {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_listener(listener: impl Fn(f32, &str) + Send + Sync + 'static) -> Self {
        Self { listener: Some(Arc::new(listener)), ..Self::default() }
    }

    /// `fraction` 介於 0..1；負值代表無法估計。
    pub fn report(&self, fraction: f32, message: impl AsRef<str>) {
        let message = message.as_ref();
        if let Ok(mut s) = self.state.lock() {
            *s = (fraction, message.to_string());
        }
        if let Some(l) = &self.listener {
            l(fraction, message);
        }
    }

    pub fn status(&self) -> (f32, String) {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    pub fn check(&self) -> anyhow::Result<()> {
        if self.is_cancelled() {
            anyhow::bail!("已取消");
        }
        Ok(())
    }
}
