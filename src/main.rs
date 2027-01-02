mod builtins;
mod chat;
mod client;
mod event;
mod paths;
mod skills;
mod tab;
mod turn;
mod ui;

use std::io;
use std::sync::Arc;

use builtins::{
    AskUser, CurrentDateTime, DeleteFile, EditFile, Fetch, Glob, ReadFile, Registry, Shell,
    WriteFile,
};
use chat::session;
use client::{EffortError, LlmClient, Model};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
#[cfg(not(windows))]
use crossterm::event::{
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use event::{AppEvent, Events};
use futures_util::StreamExt;
use ratatui::{DefaultTerminal, Frame, layout::Rect};
use skills::SkillRegistry;
use tab::Tab;
use tab::command::{ArgSource, Command};
use ui::{Highlighter, TabAction, TabInfo, TabsBar, tab_action, tab_action_at};

struct TerminalModes;

impl TerminalModes {
    fn new() -> io::Result<Self> {
        execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste)?;
        #[cfg(not(windows))]
        execute!(
            io::stdout(),
            PushKeyboardEnhancementFlags(
                KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                    | KeyboardEnhancementFlags::REPORT_EVENT_TYPES
            )
        )?;
        Ok(TerminalModes)
    }
}

impl Drop for TerminalModes {
    fn drop(&mut self) {
        #[cfg(not(windows))]
        let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
        let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
    }
}

struct App {
    highlighter: Highlighter,
    tabs: Vec<Tab>,
    tab_infos: Vec<TabInfo>,
    tab_area: Rect,
    active: usize,
    next_id: u64,
    registry: Arc<SkillRegistry>,
    events: Events,
    llm: LlmClient,
    tools: Arc<Registry>,
    sessions: Vec<String>,
    quit_pending: bool,
    running: bool,
}

impl App {
    fn start() -> App {
        let registry = Arc::new(SkillRegistry::discover());
        let events = Events::new();
        let llm = LlmClient::from_env();
        let tools = Arc::new(
            Registry::new()
                .add::<ReadFile>()
                .add::<Glob>()
                .prepared::<EditFile>()
                .prepared::<WriteFile>()
                .confirm::<DeleteFile>()
                .confirm::<Fetch>()
                .add::<CurrentDateTime>()
                .add::<AskUser>()
                .confirm::<Shell>(),
        );
        App {
            tabs: vec![Tab::new(
                0,
                events.sender(),
                Arc::clone(&registry),
                llm.default_model(),
                Arc::clone(&tools),
            )],
            tab_infos: Vec::new(),
            tab_area: Rect::default(),
            active: 0,
            next_id: 1,
            registry,
            events,
            llm,
            tools,
            sessions: session::names(),
            quit_pending: false,
            highlighter: Highlighter::new(),
            running: true,
        }
    }

    fn active_tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    fn refresh_completion(&mut self) {
        let tab = &mut self.tabs[self.active];
        tab.completer.refresh(&tab.input, |source| match source {
            ArgSource::Skills => tab.skills.names(),
            ArgSource::Efforts => tab.model.effort_names(),
            ArgSource::Models => self.llm.model_names().iter().map(String::as_str).collect(),
            ArgSource::Sessions => self.sessions.iter().map(String::as_str).collect(),
        });
    }

    fn render(&mut self, frame: &mut Frame) {
        let active = self.active;
        self.tab_infos = self
            .tabs
            .iter()
            .map(|tab| TabInfo {
                title: tab.title(),
                streaming: tab.chat.is_streaming(),
            })
            .collect();
        let tabs = TabsBar {
            tabs: &self.tab_infos,
            active,
        };
        self.tab_area = ui::draw(
            frame,
            &mut self.tabs[active],
            &tabs,
            self.quit_pending,
            &self.highlighter,
        );
    }

    fn new_tab(&mut self) {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab::new(
            id,
            self.events.sender(),
            Arc::clone(&self.registry),
            self.tabs[self.active].model.clone(),
            Arc::clone(&self.tools),
        ));
        self.active = self.tabs.len() - 1;
    }

    fn close_active(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.cancel();
        }
        self.tabs.remove(self.active);
        if self.tabs.is_empty() {
            self.running = false;
        } else {
            self.active = self.active.min(self.tabs.len() - 1);
        }
    }

    fn apply_tab_action(&mut self, action: TabAction) {
        match action {
            TabAction::Switch(idx) => self.active = idx,
            TabAction::New => self.new_tab(),
            TabAction::Close => self.close_active(),
        }
    }

    fn on_key(&mut self, key: KeyEvent) {
        if let Some(action) = tab_action(key, self.tabs.len()) {
            self.apply_tab_action(action);
            self.quit_pending = false;
            return;
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if self.active_tab().discard_draft() {
                return;
            }
            if self.quit_pending {
                self.running = false;
            }
            self.quit_pending = true;
            return;
        }
        self.quit_pending = false;
        if let Some(command) = self.tabs[self.active].on_key(key, &self.llm) {
            self.run_command(command);
        }
    }

    fn run_command(&mut self, command: Command) {
        match command {
            Command::Quit => self.running = false,
            Command::Close => self.close_active(),
            Command::Clear => self.active_tab().clear(),
            Command::Skills => self.active_tab().list_skills(),
            Command::ActivateSkill(Some(name)) => self.active_tab().activate_skill(&name),
            Command::ActivateSkill(None) => self
                .active_tab()
                .chat
                .notice("usage: /skill <name>".to_string()),
            Command::Effort(name) => self.set_effort(name),
            Command::Model(name) => self.set_model(name),
            Command::Save(name) => {
                self.active_tab().save(name);
                self.sessions = session::names();
            }
            Command::Load(Some(name)) => match session::load(&name) {
                Ok(session) => {
                    let model = session.model.clone();
                    let effort = session.effort.clone();
                    self.active_tab().restore(name, session);
                    if self.llm.has_model(&model) {
                        self.active_tab().model = Model::new(model);
                        let _ = self.active_tab().model.set_effort(&effort);
                        self.load_model_info();
                    }
                }
                Err(e) => self.active_tab().chat.notice(e),
            },
            Command::Load(None) => self
                .active_tab()
                .chat
                .notice("usage: /load <name>".to_string()),
            Command::Shell { command, send } => self.active_tab().run_shell(command, send),
        }
    }

    fn set_model(&mut self, name: Option<String>) {
        let names = self.llm.model_names();
        let usage = if names.is_empty() {
            "/model <name>".to_string()
        } else {
            format!("/model <{}>", names.join("|"))
        };
        let notice = match name {
            None => format!(
                "model: {}; set with {usage}",
                self.active_tab().model.name()
            ),
            Some(name) => {
                if self.llm.has_model(&name) {
                    self.active_tab().model = Model::new(name);
                    self.load_model_info();
                    format!(
                        "model: {}; effort reset to max",
                        self.active_tab().model.name()
                    )
                } else {
                    format!("unknown model: {name}; use {usage}")
                }
            }
        };
        self.active_tab().chat.notice(notice);
    }

    fn load_model_info(&self) {
        let tab = &self.tabs[self.active];
        let id = tab.id;
        let fetch = self.llm.fetch_model_info(&tab.model);
        let tx = self.events.sender();
        tokio::spawn(async move {
            let _ = tx.send(AppEvent::ModelInfo {
                id,
                info: fetch.await,
            });
        });
    }

    fn set_effort(&mut self, name: Option<String>) {
        let model = &mut self.active_tab().model;
        let usage = format!("/effort <{}>", model.effort_names().join("|"));
        let notice = match name {
            None => format!("effort: {}; set with {usage}", model.effort_label()),
            Some(name) => match model.set_effort(&name) {
                Ok(label) => format!("effort: {label}"),
                Err(EffortError::Unknown) => format!("unknown level: {name}; use {usage}"),
                Err(EffortError::Unsupported(label)) => {
                    format!("{} does not support {label}; use {usage}", model.name())
                }
            },
        };
        self.active_tab().chat.notice(notice);
    }

    fn on_terminal_event(&mut self, event: Option<io::Result<Event>>) -> bool {
        match event {
            Some(Ok(Event::Key(key))) if key.kind == KeyEventKind::Press => {
                self.on_key(key);
                true
            }
            Some(Ok(Event::Paste(text))) => {
                let tab = self.active_tab();
                if tab.turn.awaiting_approval() {
                    tab.turn.approval.editor.paste(&text);
                } else {
                    tab.input.insert_str(&text);
                }
                true
            }
            Some(Ok(Event::Mouse(mouse))) => {
                if let Some(action) = tab_action_at(mouse, self.tab_area, &self.tab_infos) {
                    self.apply_tab_action(action);
                    true
                } else {
                    let tab = &mut self.tabs[self.active];
                    tab.view
                        .on_mouse(mouse, tab.chat.messages(), &self.highlighter)
                }
            }
            Some(Ok(Event::Resize(..))) => true,
            Some(Err(_)) | None => {
                self.running = false;
                false
            }
            _ => false,
        }
    }

    fn on_event(&mut self, event: AppEvent) {
        match event {
            AppEvent::ModelInfo { id, mut info } => {
                if let Some(models) = info.available.take() {
                    self.llm.set_available(models);
                }
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                    tab.model.apply_info(info);
                }
            }
            AppEvent::Turn(tagged) => {
                let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == tagged.id) else {
                    return;
                };
                tab.turn
                    .on_event(tagged, &mut tab.chat, &self.llm, &tab.model);
            }
        }
    }

    async fn run(&mut self, terminal: &mut DefaultTerminal) -> io::Result<()> {
        self.load_model_info();
        let mut term_events = EventStream::new();
        let mut dirty = true;
        while self.running {
            if dirty {
                self.refresh_completion();
                terminal.draw(|frame| self.render(frame))?;
            }
            dirty = tokio::select! {
                term_event = term_events.next() => self.on_terminal_event(term_event),
                event = self.events.recv() => {
                    let mut next = event;
                    while let Some(event) = next {
                        self.on_event(event);
                        next = self.events.try_recv();
                    }
                    true
                }
            };
        }
        Ok(())
    }
}

fn main() -> io::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut app = App::start();
    let result = ratatui::run(|terminal| {
        let _terminal_modes = TerminalModes::new()?;
        rt.block_on(app.run(terminal))
    });
    rt.shutdown_background();
    result
}
