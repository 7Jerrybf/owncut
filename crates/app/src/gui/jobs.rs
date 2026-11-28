//! 背景工作：在其他執行緒執行，完成後回到介面執行緒套用到專案。

use anyhow::{Result, anyhow};
use eframe::egui;
use owncut_core::{Project, Task};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// 完成後套用到目前專案，回傳顯示給使用者的訊息。
pub type Apply = Box<dyn FnOnce(&mut Project) -> Result<String> + Send>;

pub struct Job {
    pub name: String,
    pub task: Task,
    result: Receiver<Result<Apply>>,
}

#[derive(Default)]
pub struct Jobs {
    pub running: Vec<Job>,
}

impl Jobs {
    pub fn spawn(
        &mut self,
        ctx: &egui::Context,
        name: impl Into<String>,
        work: impl FnOnce(&Task) -> Result<Apply> + Send + 'static,
    ) {
        let (tx, rx) = channel();
        let repaint = ctx.clone();
        let task = Task::with_listener(move |_, _| repaint.request_repaint());
        let worker = task.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work(&worker));
            ctx.request_repaint();
        });
        self.running.push(Job { name: name.into(), task, result: rx });
    }

    pub fn is_running(&self, name: &str) -> bool {
        self.running.iter().any(|j| j.name == name)
    }

    /// 取出已結束的工作。
    pub fn finished(&mut self) -> Vec<(String, Result<Apply>)> {
        let mut done = Vec::new();
        self.running.retain(|job| match job.result.try_recv() {
            Ok(r) => {
                // 已取消的工作不套用結果。
                if !job.task.is_cancelled() {
                    done.push((job.name.clone(), r));
                }
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                done.push((job.name.clone(), Err(anyhow!("工作異常中止"))));
                false
            }
        });
        done
    }

    /// 取消 `keep` 以外的工作。
    pub fn cancel_except(&mut self, keep: &[&str]) {
        self.running.retain(|j| {
            let kept = keep.contains(&j.name.as_str());
            if !kept {
                j.task.cancel();
            }
            kept
        });
    }

    pub fn cancel_all(&mut self) {
        for j in &self.running {
            j.task.cancel();
        }
        self.running.clear();
    }
}
