//! Stan powłoki: zmienne, aliasy, historia, zadania w tle.

use std::collections::{BTreeMap, BTreeSet};
use std::process::Child;

pub struct Job {
    pub id: usize,
    pub pid: u32,
    pub child: Option<Child>,
    pub command: String,
}

pub struct Shell {
    pub vars: BTreeMap<String, String>,
    pub exported: BTreeSet<String>,
    pub aliases: BTreeMap<String, String>,
    pub history: Vec<String>,
    pub jobs: Vec<Job>,
    pub last_status: i32,
    pub should_exit: Option<i32>,
    pub interactive: bool,
    next_job_id: usize,
}

impl Shell {
    pub fn new(interactive: bool) -> Self {
        let mut shell = Shell {
            vars: BTreeMap::new(),
            exported: BTreeSet::new(),
            aliases: BTreeMap::new(),
            history: Vec::new(),
            jobs: Vec::new(),
            last_status: 0,
            should_exit: None,
            interactive,
            next_job_id: 1,
        };
        // Środowisko procesu staje się wyeksportowanymi zmiennymi powłoki.
        for (key, value) in std::env::vars() {
            shell.exported.insert(key.clone());
            shell.vars.insert(key, value);
        }
        if let Ok(cwd) = std::env::current_dir() {
            shell.set_var("PWD", &cwd.to_string_lossy(), true);
        }
        shell
    }

    pub fn get_var(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(|s| s.as_str())
    }

    pub fn set_var(&mut self, name: &str, value: &str, export: bool) {
        self.vars.insert(name.to_string(), value.to_string());
        if export {
            self.exported.insert(name.to_string());
        }
    }

    pub fn unset_var(&mut self, name: &str) {
        self.vars.remove(name);
        self.exported.remove(name);
    }

    /// Środowisko dla procesu potomnego: tylko wyeksportowane zmienne.
    pub fn child_env(&self) -> Vec<(String, String)> {
        self.exported
            .iter()
            .filter_map(|name| self.vars.get(name).map(|v| (name.clone(), v.clone())))
            .collect()
    }

    pub fn add_job(&mut self, pid: u32, child: Child, command: String) -> usize {
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.jobs.push(Job {
            id,
            pid,
            child: Some(child),
            command,
        });
        id
    }

    /// Usuwa zakończone zadania, zwraca opisy tych, które właśnie się skończyły.
    pub fn reap_jobs(&mut self) -> Vec<String> {
        let mut done = Vec::new();
        self.jobs.retain_mut(|job| match job.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(Some(status)) => {
                    done.push(format!(
                        "[{}] Done ({}) {}",
                        job.id,
                        status.code().unwrap_or(-1),
                        job.command
                    ));
                    false
                }
                Ok(None) => true,
                Err(_) => false,
            },
            None => false,
        });
        done
    }
}
