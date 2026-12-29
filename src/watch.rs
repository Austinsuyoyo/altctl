//! `altctl watch`: the picture on the whole terminal, with buttons for keys, mouse and fingers.

use crate::engine;
use crate::files::Paths;
use crate::panel::{Button, Job, Panel, Step, Who};
use crate::picture::Picture;
use crate::platform::{self, Place};
use crate::report;
use crate::screen::{View, WIDEST};
use crate::server::Api;
use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyEventKind, MouseButton, MouseEventKind};
use crossterm::style::Print;
use crossterm::terminal::{self, BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{execute, queue};
use jiff::Timestamp;
use std::io::{self, Stdout, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_secs(5);
/// Only presses. The mouse capture of crossterm also reports every move, and that is much for a phone.
const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1006h";
const MOUSE_OFF: &str = "\x1b[?1006l\x1b[?1000l";

type Facts = Result<Picture, String>;

enum News {
    Facts(Box<Facts>),
    /// A question to the server is over. The text is for the user.
    Done(Result<Option<String>, String>),
}

/// Gives the terminal back as it was, also after an error.
struct Terminal(Stdout);

impl Terminal {
    fn take() -> io::Result<Terminal> {
        terminal::enable_raw_mode()?;
        let mut terminal = Terminal(io::stdout());
        execute!(terminal.0, EnterAlternateScreen, Hide, Print(MOUSE_ON))?;
        Ok(terminal)
    }

    fn draw(&mut self, lines: &[String], height: usize) -> io::Result<()> {
        // All at once, and without a clear of the whole window: nothing flickers.
        queue!(self.0, BeginSynchronizedUpdate)?;
        for (y, line) in lines.iter().enumerate().take(height) {
            // The clear comes first: after a full line it would take the last character away.
            queue!(self.0, MoveTo(0, y as u16), Clear(ClearType::UntilNewLine), Print(line))?;
        }
        if lines.len() < height {
            queue!(self.0, MoveTo(0, lines.len() as u16), Clear(ClearType::FromCursorDown))?;
        }
        queue!(self.0, EndSynchronizedUpdate)?;
        self.0.flush()
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = execute!(self.0, Print(MOUSE_OFF), Show, LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

fn place(paths: &Paths, who: &Who) -> Result<Place, String> {
    platform::find(who.platform).map(|p| paths.at(p)).ok_or_else(|| "this platform is not here any more".into())
}

/// Reads the facts again and again, and does the jobs in between. Ends when nobody listens any more.
fn work(paths: &Paths, api: &Api, jobs: &Receiver<Job>, news: &Sender<News>) {
    loop {
        let answer = match jobs.recv_timeout(REFRESH) {
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) | Ok(Job::Read) => None,
            Ok(Job::Look(who)) => Some(place(paths, &who).and_then(|p| engine::look(&p, api, &who.account)).map(|()| None)),
            Ok(Job::Spend(w)) => {
                let used = place(paths, &w.who).and_then(|p| engine::spend(&p, api, &w.who.account, &w.grant));
                Some(used.map(|(email, kind)| Some(format!("used: {} of {email}", report::kind(kind)))))
            }
        };
        // First what is true now, so that nobody decides on old numbers.
        let sent = news.send(News::Facts(Box::new(Picture::load(paths, api))));
        if sent.is_err() || answer.is_some_and(|a| news.send(News::Done(a)).is_err()) {
            return;
        }
    }
}

fn view(facts: Option<&Facts>, panel: &Panel, width: usize, height: usize, color: bool) -> View {
    let lines = |text: &str| View { lines: text.lines().map(|l| l.chars().take(width).collect()).collect(), buttons: Vec::new() };
    match facts {
        None => lines("  reads the accounts"),
        Some(Err(e)) => lines(e),
        Some(Ok(picture)) => picture.screen(width.min(WIDEST), Timestamp::now(), color).full(height, panel),
    }
}

pub fn run(paths: Paths, api: Api, color: bool) -> io::Result<()> {
    let (tell, news) = channel::<News>();
    let (order, jobs) = channel::<Job>();
    let _ = order.send(Job::Read);
    // Not on this thread, so that keys and a new size never wait for the network.
    thread::spawn({
        let paths = paths.clone();
        move || work(&paths, &api, &jobs, &tell)
    });
    let mut terminal = Terminal::take()?;
    let mut facts: Option<Facts> = None;
    let mut panel = Panel::default();
    let mut buttons: Vec<Button> = Vec::new();
    let mut drawn: Option<Instant> = None;
    loop {
        for new in news.try_iter() {
            match new {
                News::Facts(f) => facts = Some(*f),
                News::Done(answer) => panel.done(answer),
            }
            drawn = None;
        }
        // Once a second for the clock.
        if drawn.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
            let (width, height) = terminal::size()?;
            let (width, height) = (usize::from(width).max(1), usize::from(height).max(1));
            let view = view(facts.as_ref(), &panel, width, height, color);
            terminal.draw(&view.lines, height)?;
            (buttons, drawn) = (view.buttons, Some(Instant::now()));
        }
        if !event::poll(Duration::from_millis(100))? {
            continue;
        }
        let step = match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => panel.key(key, &buttons),
            Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) => panel.click(m.column.into(), m.row.into(), &buttons),
            Event::Resize(..) => Step::Stay,
            _ => continue,
        };
        match step {
            Step::Stay => {}
            Step::Quit => return Ok(()),
            Step::Work(job) => drop(order.send(job)),
            Step::Auto(who) => {
                if let Some(Ok(picture)) = &mut facts {
                    panel.said = picture.change_auto(&paths, &who).err().map(Err);
                }
            }
        }
        // The next turn draws at once.
        drawn = None;
    }
}
