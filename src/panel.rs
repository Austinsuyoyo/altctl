//! What the user can press in `altctl watch`, and what follows. Knows no terminal, no file and no server.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::ops::Range;

/// An account of a platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Who {
    /// Its key.
    pub platform: &'static str,
    pub account: String,
}

/// A saved reset of an account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub who: Who,
    pub grant: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Settings,
    Refresh,
    Quit,
    /// To the accounts. In a question it means no.
    Back,
    /// Changes whether altctl spends full resets of this account by itself.
    Auto(Who),
    /// Shows what a reset would do.
    Ask(Wanted),
    Spend(Wanted),
}

/// Where an action is on the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub action: Action,
    pub x: Range<usize>,
    pub y: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Page {
    #[default]
    Accounts,
    Settings,
    Ask(Wanted),
}

/// Work that waits for a server, so another thread does it.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Read,
    Look(Who),
    Spend(Wanted),
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Stay,
    Quit,
    Auto(Who),
    Work(Job),
}

#[derive(Debug, Default)]
pub struct Panel {
    pub page: Page,
    pub focus: Option<Action>,
    /// A question to the server that has no answer yet. No second one starts before that.
    pub waits: Option<&'static str>,
    /// What came of the last action.
    pub said: Option<Result<String, String>>,
}

impl Panel {
    pub fn press(&mut self, action: Action) -> Step {
        if self.waits.is_some() && matches!(action, Action::Ask(_) | Action::Spend(_)) {
            return Step::Stay;
        }
        self.said = None;
        self.focus = matches!(action, Action::Auto(_)).then(|| action.clone());
        match action {
            Action::Quit => Step::Quit,
            Action::Refresh => Step::Work(Job::Read),
            Action::Auto(who) => Step::Auto(who),
            Action::Settings => {
                self.page = Page::Settings;
                Step::Stay
            }
            Action::Back => {
                self.page = Page::Accounts;
                Step::Stay
            }
            Action::Ask(wanted) => {
                // One careless Enter must not spend it.
                self.focus = Some(Action::Back);
                self.waits = Some("Asks the server how much is used");
                self.page = Page::Ask(wanted.clone());
                Step::Work(Job::Look(wanted.who))
            }
            // Only from the question about the same reset.
            Action::Spend(wanted) if self.page == Page::Ask(wanted.clone()) => {
                self.page = Page::Accounts;
                self.waits = Some("Uses the reset");
                Step::Work(Job::Spend(wanted))
            }
            Action::Spend(_) => Step::Stay,
        }
    }

    /// The other thread is ready with a `Look` or a `Spend`.
    pub fn done(&mut self, answer: Result<Option<String>, String>) {
        self.waits = None;
        self.said = answer.transpose();
    }

    fn go(&mut self, buttons: &[Button], back: bool) {
        let at = buttons.iter().position(|b| Some(&b.action) == self.focus.as_ref());
        let n = buttons.len();
        let to = match (at, back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n.saturating_sub(1),
        };
        self.focus = buttons.get(to).map(|b| b.action.clone());
    }

    /// `buttons`: what the screen shows now.
    pub fn key(&mut self, key: KeyEvent, buttons: &[Button]) -> Step {
        let accounts = self.page == Page::Accounts;
        let action = match key.code {
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Action::Quit,
            KeyCode::Char('q') | KeyCode::Esc => {
                if accounts {
                    Action::Quit
                } else {
                    Action::Back
                }
            }
            KeyCode::Char('s') if accounts => Action::Settings,
            KeyCode::Char('r') if accounts => Action::Refresh,
            KeyCode::Tab | KeyCode::Down | KeyCode::Right => {
                self.go(buttons, false);
                return Step::Stay;
            }
            KeyCode::BackTab | KeyCode::Up | KeyCode::Left => {
                self.go(buttons, true);
                return Step::Stay;
            }
            KeyCode::Enter | KeyCode::Char(' ') => match buttons.iter().find(|b| Some(&b.action) == self.focus.as_ref()) {
                Some(b) => b.action.clone(),
                None => return Step::Stay,
            },
            _ => return Step::Stay,
        };
        self.press(action)
    }

    pub fn click(&mut self, x: usize, y: usize, buttons: &[Button]) -> Step {
        // A finger is larger than a line: the line above and below count too when nothing else is there.
        let near = buttons.iter().filter(|b| b.x.contains(&x) && b.y.abs_diff(y) <= 1).min_by_key(|b| b.y.abs_diff(y));
        near.map_or(Step::Stay, |b| self.press(b.action.clone()))
    }
}
