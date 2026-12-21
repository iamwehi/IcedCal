//! The window's side of syncing: which accounts there are, when each one syncs, and
//! taking in what a sync brought back. The talking happens in `sync`.

use std::time::Duration;

use chrono::Utc;
use iced::Task;

use crate::app::{AccountState, App, Message};
use crate::sync::{self, Job, Report};

/// How long changes made here wait before going up, so a burst of edits goes together.
const SETTLE: Duration = Duration::from_millis(1500);

impl App {
    /// Match the account list to `config.toml`. An account that is gone takes its
    /// calendars off this computer; a new one starts syncing.
    pub(crate) fn reconcile_accounts(&mut self, startup: bool) {
        if self.demo {
            return;
        }
        let wanted = self.config.accounts.clone();
        let mut next = Vec::new();
        for def in wanted {
            let id = def.id();
            match self.accounts.iter().position(|a| a.id == id) {
                Some(i) => {
                    let mut a = self.accounts.remove(i);
                    if a.def.password != def.password {
                        a.error = None;
                    }
                    a.def = def;
                    next.push(a);
                }
                None => next.push(AccountState {
                    def,
                    id,
                    syncing: false,
                    again: false,
                    last_sync: None,
                    error: None,
                    scheduled: false,
                    deleted: Vec::new(),
                }),
            }
        }
        let mut gone: Vec<String> = self.accounts.drain(..).map(|a| a.id).collect();
        // Calendars of an account removed from the file while the window was closed.
        if startup {
            gone.extend(
                self.store
                    .calendars
                    .iter()
                    .filter_map(|c| c.account.clone()),
            );
        }
        gone.retain(|id| !next.iter().any(|a: &AccountState| &a.id == id));
        gone.sort();
        gone.dedup();
        for id in &gone {
            self.store.drop_account(id);
        }
        let fresh: Vec<String> = next
            .iter()
            .filter(|a| a.last_sync.is_none() && !a.syncing)
            .map(|a| a.id.clone())
            .collect();
        self.accounts = next;
        if !startup {
            for id in fresh {
                self.request_sync(&id);
            }
        }
    }

    /// Ask for a sync soon (a new account, a changed password).
    fn request_sync(&mut self, id: &str) {
        if let Some(a) = self.accounts.iter_mut().find(|a| a.id == id) {
            a.error = None;
        }
        self.pending_now.push(id.to_string());
    }

    /// Start a sync now, or mark it to run again after the one under way.
    pub(crate) fn sync_account(&mut self, id: &str) -> Task<Message> {
        if self.demo {
            return Task::none();
        }
        let Some(a) = self.accounts.iter_mut().find(|a| a.id == id) else {
            return Task::none();
        };
        if a.syncing {
            a.again = true;
            return Task::none();
        }
        a.syncing = true;
        a.again = false;
        let job = Job::from_store(&self.store, &a.def);
        Task::perform(sync::run(job), |r| Message::Synced(Box::new(r)))
    }

    /// After each update: send changes made here, once they settle.
    pub(crate) fn schedule_uploads(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        for id in std::mem::take(&mut self.pending_now) {
            tasks.push(self.sync_account(&id));
        }
        if self.demo || self.store.dirty().next().is_none() && !self.store.has_tombstones() {
            return Task::batch(tasks);
        }
        for id in self.store.accounts_to_push() {
            let Some(a) = self.accounts.iter_mut().find(|a| a.id == id) else {
                continue;
            };
            // A failing account waits for the next periodic try.
            if a.syncing || a.scheduled || a.error.is_some() {
                continue;
            }
            a.scheduled = true;
            tasks.push(Task::perform(tokio::time::sleep(SETTLE), move |_| {
                Message::SyncDue(id.clone())
            }));
        }
        Task::batch(tasks)
    }

    /// Take in what a sync did and found.
    pub(crate) fn synced(&mut self, mut report: Report) -> Task<Message> {
        let id = report.account.clone();
        let Some(pos) = self.accounts.iter().position(|a| a.id == id) else {
            return Task::none(); // removed while it ran
        };
        let deleted = &mut self.accounts[pos].deleted;
        if !deleted.is_empty() {
            if let Some(listed) = &mut report.calendars {
                // One the listing leaves out is gone for good: stop watching for it.
                deleted.retain(|d| listed.iter().any(|c| &c.href == d));
                listed.retain(|c| !deleted.contains(&c.href));
            }
            report.pulled.retain(|p| !deleted.contains(&p.href));
        }
        let taken = sync::take(&mut self.store, &report);
        let (lost, unreadable) = (taken.lost, taken.unreadable);

        let now = Utc::now().with_timezone(&self.tz).naive_local();
        let a = &mut self.accounts[pos];
        a.syncing = false;
        a.error = report.error.clone();
        if report.error.is_none() {
            a.last_sync = Some(now);
        }
        let name = a.def.name.clone();
        let again = a.again && report.error.is_none();
        if lost > 0 {
            self.say(if lost == 1 {
                format!("An event changed on {name} before your change reached it; the server's version was kept.")
            } else {
                format!("{lost} events changed on {name} before your changes reached them; the server's versions were kept.")
            });
        } else if unreadable > 0 {
            self.say(format!(
                "{unreadable} events on {name} could not be read and are not shown."
            ));
        }
        self.refresh();
        if again {
            self.sync_account(&id)
        } else {
            Task::none()
        }
    }
}
