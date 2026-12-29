//! Single shared owner of the notes data and write queue (`DV-DATA-1`, `DV-DATA-2`).

use std::collections::VecDeque;

use gpui_kit::*;
use starter_app_config::NotesStore;
use starter_app_core::Error;
use starter_app_core::notes::{Note, NoteList};
use tokio::sync::oneshot;

use crate::runtime;

pub(crate) enum LoadState {
    Loading,
    Ready(NoteList),
    Error,
}

enum WriteOp {
    Add {
        note: Note,
        reply: oneshot::Sender<Result<(), String>>,
    },
    Delete {
        id: String,
        reply: oneshot::Sender<Result<(), String>>,
    },
}

struct SharedNotesModel(Entity<NotesModel>);

impl Global for SharedNotesModel {}

pub(crate) struct NotesModel {
    state: LoadState,
    saving: bool,
    queue: VecDeque<WriteOp>,
}

impl NotesModel {
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(shared) = cx.try_global::<SharedNotesModel>() {
            return shared.0.clone();
        }
        let entity = cx.new(|cx| {
            let mut model = Self {
                state: LoadState::Loading,
                saving: false,
                queue: VecDeque::new(),
            };
            model.load(cx);
            model
        });
        cx.set_global(SharedNotesModel(entity.clone()));
        entity
    }

    pub fn state(&self) -> &LoadState {
        &self.state
    }

    pub fn is_saving(&self) -> bool {
        self.saving || !self.queue.is_empty()
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.state = LoadState::Loading;
        cx.notify();

        #[cfg(test)]
        let latch = cx
            .try_global::<crate::notes::TestLatches>()
            .and_then(|l| l.load.clone());

        let path = NotesStore::default_path();
        cx.spawn(async move |this, cx| {
            let res = runtime::blocking(move || {
                #[cfg(test)]
                if let Some(latch) = latch {
                    latch.pause();
                }
                NotesStore::new(path).load().map_err(|e| Error::Storage {
                    context: "notes".into(),
                    detail: e.to_string(),
                })
            })
            .await;

            let _ = this.update(cx, |m, cx| {
                match res {
                    Ok(Ok(list)) => m.state = LoadState::Ready(list),
                    Ok(Err(err)) => {
                        tracing::warn!("failed to read notes: {err}");
                        m.state = LoadState::Error;
                    }
                    Err(err) => {
                        tracing::warn!("background notes read failed: {err}");
                        m.state = LoadState::Error;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn enqueue_add(
        &mut self,
        note: Note,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        self.queue.push_back(WriteOp::Add { note, reply: tx });
        self.process_next(cx);
        rx
    }

    pub fn enqueue_delete(
        &mut self,
        id: String,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        self.queue.push_back(WriteOp::Delete { id, reply: tx });
        self.process_next(cx);
        rx
    }

    fn process_next(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(op) = self.queue.pop_front() else {
            return;
        };
        let LoadState::Ready(current) = &self.state else {
            let reply = match op {
                WriteOp::Add { reply, .. } | WriteOp::Delete { reply, .. } => reply,
            };
            let _ = reply.send(Err("Notes are not loaded yet.".into()));
            return;
        };

        let mut next_list = current.clone();
        let (is_add, reply, err_msg) = match op {
            WriteOp::Add { note, reply } => {
                next_list.add(note);
                (
                    true,
                    reply,
                    "The note was not saved. Check that the disk is not full, then try again.",
                )
            }
            WriteOp::Delete { id, reply } => {
                if !next_list.remove(&id) {
                    let _ = reply.send(Ok(()));
                    self.process_next(cx);
                    return;
                }
                (
                    false,
                    reply,
                    "Could not delete the note. Open the log for details.",
                )
            }
        };

        self.saving = true;
        cx.notify();

        #[cfg(test)]
        let latch = cx
            .try_global::<crate::notes::TestLatches>()
            .and_then(|l| l.save.clone());

        let path = NotesStore::default_path();
        let to_save = next_list.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime::blocking(move || {
                #[cfg(test)]
                if let Some(latch) = latch {
                    latch.pause();
                }
                NotesStore::new(path)
                    .save(&to_save)
                    .map_err(|e| Error::Storage {
                        context: "notes".into(),
                        detail: e.to_string(),
                    })
            })
            .await;

            let _ = this.update(cx, |m, cx| {
                m.saving = false;
                let outcome = match res {
                    Ok(Ok(())) => {
                        m.state = LoadState::Ready(next_list);
                        Ok(())
                    }
                    Ok(Err(err)) => {
                        if is_add {
                            tracing::warn!("failed to save note: {err}");
                        } else {
                            tracing::warn!("failed to delete note: {err}");
                        }
                        Err(err_msg.into())
                    }
                    Err(err) => {
                        if is_add {
                            tracing::warn!("background note save failed: {err}");
                        } else {
                            tracing::warn!("background note delete failed: {err}");
                        }
                        Err(err_msg.into())
                    }
                };
                let _ = reply.send(outcome);
                m.process_next(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{AppContext as _, TestAppContext};
    use starter_app_config::NotesStore;
    use starter_app_core::notes::Note;

    use super::{LoadState, NotesModel};

    #[gpui_kit::test]
    async fn queued_adds_run_sequentially_and_keep_both(cx: &mut TestAppContext) {
        let _guard = crate::test_support::serial();
        crate::test_support::isolate_config_dir();
        let path = NotesStore::default_path();
        let _ = std::fs::remove_file(&path);

        cx.executor().allow_parking();
        cx.update(crate::init_ui);
        let model = cx.update(NotesModel::global);

        let start = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            if cx.read_entity(&model, |m, _| matches!(m.state(), LoadState::Ready(_))) {
                break;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let latch = crate::test_support::BackgroundLatch::new();
        cx.update(|cx| {
            cx.set_global(crate::notes::TestLatches {
                load: None,
                save: Some(latch.clone()),
            });
        });

        let mut rx1 = cx.update_entity(&model, |m, cx| {
            m.enqueue_add(Note::new("1", "First", 1).unwrap(), cx)
        });
        let start = std::time::Instant::now();
        while !latch.is_entered() {
            cx.run_until_parked();
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        // Queue a second add while the first save is paused.
        let mut rx2 = cx.update_entity(&model, |m, cx| {
            m.enqueue_add(Note::new("2", "Second", 2).unwrap(), cx)
        });
        cx.run_until_parked();

        latch.release();
        let start = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            if cx.read_entity(&model, |m, _| !m.is_saving()) {
                break;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(rx1.try_recv(), Ok(Ok(())));
        assert_eq!(rx2.try_recv(), Ok(Ok(())));
        cx.update(|cx| cx.remove_global::<crate::notes::TestLatches>());

        let on_disk = NotesStore::new(path).load().unwrap();
        let texts: Vec<&str> = on_disk.items().iter().map(|n| n.text.as_str()).collect();
        assert_eq!(texts, vec!["Second", "First"]);
    }
}
