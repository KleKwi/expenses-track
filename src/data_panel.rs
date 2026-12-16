use super::*;
use expenses_track::storage::{Snapshot, Worker};
use std::path::PathBuf;
fn file_name(kind: &str) -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("expenses-{kind}-{stamp}.sqlite3")
}
enum Job {
    Save(PathBuf),
    Check(PathBuf, Option<Snapshot>),
    Replace(PathBuf, Snapshot, i64, PathBuf),
}
impl Job {
    fn run(
        self,
        saved: &mut Option<(PathBuf, Snapshot)>,
        w: &Worker,
    ) -> Result<(Stage, String, bool), String> {
        let lost = "未收到数据库回执，请核对文件与账本后再操作";
        match self {
            Self::Save(dir) => {
                let path = dir.join(file_name("backup"));
                let info = w.snapshot(path.clone())?.recv().map_err(|_| lost)??;
                *saved = Some((path.clone(), info.clone()));
                Ok((
                    Stage::Data,
                    format!("已备份 {} 笔 · {}", info.count, path.display()),
                    false,
                ))
            }
            Self::Check(path, expected) => {
                let (info, rev) = w
                    .inspect_restore(path.clone())?
                    .recv()
                    .map_err(|_| lost)??;
                if expected.is_some_and(|v| v != info) {
                    return Err("备份文件已变化，请重新选择并核对".into());
                }
                let safe = path.with_file_name(file_name("before-restore"));
                Ok((
                    Stage::Replace(path, info, rev, safe),
                    "校验通过，请核对备份和安全副本路径".into(),
                    false,
                ))
            }
            Self::Replace(path, info, rev, safe) => {
                w.restore(path, info, rev, safe.clone())?
                    .recv()
                    .map_err(|_| lost)??;
                Ok((
                    Stage::Data,
                    format!("已恢复账本 · 安全副本：{}", safe.display()),
                    true,
                ))
            }
        }
    }
}
impl Desktop {
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn selected_data(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.run_data(
            if path.is_dir() {
                Job::Save(path)
            } else {
                Job::Check(path, None)
            },
            cx,
        )
    }
    pub(super) fn data_action(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let a = &mut self.settings;
        match (id, &a.stage) {
            ("data-panel", Stage::Edit) | ("data-cancel", Stage::Replace(..)) => {
                a.stage = Stage::Data;
                a.message = "备份与恢复 · 仅在本机处理".into()
            }
            ("data-recent0" | "data-recent1" | "data-recent2", Stage::Data) => {
                let index = match id {
                    "data-recent0" => 0,
                    "data-recent1" => 1,
                    _ => 2,
                };
                if let Some((path, info)) = a.backups.get(index).cloned() {
                    self.run_data(Job::Check(path, Some(info)), cx)
                }
            }
            ("data-save" | "data-open", Stage::Data) => {
                let save = id == "data-save";
                let paths = cx.prompt_for_paths(PathPromptOptions {
                    files: !save,
                    directories: save,
                    multiple: false,
                    prompt: None,
                });
                self.busy = true;
                cx.spawn(async move |view, cx| {
                    let result = paths.await;
                    let _ = view.update(cx, |s, cx| {
                        s.busy = false;
                        match result {
                            Ok(Ok(Some(mut paths))) if paths.len() == 1 => {
                                let path = paths.remove(0);
                                s.run_data(
                                    if save {
                                        Job::Save(path)
                                    } else {
                                        Job::Check(path, None)
                                    },
                                    cx,
                                )
                            }
                            Ok(Ok(_)) => {}
                            _ => s.settings.message = "无法打开文件选择器".into(),
                        };
                        cx.notify()
                    });
                })
                .detach();
            }
            ("data-replace", Stage::Replace(path, info, rev, safe)) => {
                let job = Job::Replace(path.clone(), info.clone(), *rev, safe.clone());
                self.run_data(job, cx)
            }
            _ => {}
        }
        Ok(())
    }
    fn run_data(&mut self, job: Job, cx: &mut Context<Self>) {
        let Some(worker) = self.worker.clone() else {
            self.settings.message = "账本不可用".into();
            return;
        };
        self.busy = true;
        self.settings.stage = Stage::Data;
        self.settings.message = "正在处理账本，请勿关闭窗口…".into();
        let task = cx.background_executor().spawn(async move {
            {
                let mut saved = None;
                let result = job.run(&mut saved, &worker);
                (result, saved)
            }
        });
        cx.spawn(async move |view, cx| {
            let (result, saved) = task.await;
            let _ = view.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Err(e) => s.settings.message = e,
                    Ok((stage, message, restored)) => {
                        s.settings.stage = stage;
                        if let Some(record) = saved {
                            s.settings.backups.insert(0, record);
                            s.settings.backups.truncate(3);
                        }
                        s.settings.message = message;
                        if restored {
                            s.overview = None;
                            s.month = 0;
                            s.pages = 1;
                            s.rows.clear();
                            s.filters = crate::Filters::new(cx);
                            s.applied = Default::default();
                            s.import_page = Default::default();
                            s.draft = None;
                            s.uncertain = false;
                            let active = s.assistant.active.take();
                            s.assistant = crate::assistant::Assistant::new(cx);
                            s.assistant.active = active;
                            s.assistant.message = "账本已恢复，原问答已清除".into();
                            s.request(None, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
