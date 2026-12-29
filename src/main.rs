mod builtins;
mod chat;
mod client;
mod clipboard;
mod command;
mod input;
mod skills;
mod tab;
mod turn;
mod ui;

use std::io;
use std::sync::Arc;

#[cfg(windows)]
use builtins::Powershell;
#[cfg(not(windows))]
use builtins::ShellCommand;
use builtins::{
    CurrentDateTime, DeleteFile, EditFile, Fetch, OpenFile, WriteFile, http_client,
};
use client::{EffortError, LlmClient};
use command::{ArgSource, Command};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
#[cfg(not(windows))]
use crossterm::event::{
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use futures::StreamExt;
use ratatui::{DefaultTerminal, Frame};
use skills::SkillRegistry;
use tab::Tab;
use tools::ToolRegistry;
use turn::{TaggedEvent, TurnEvents};
use ui::{TabAction, TabInfo, TabsBar};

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
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    registry: Arc<SkillRegistry>,
    turn_events: TurnEvents,
    llm: LlmClient,
    tools: ToolRegistry,
    quit_pending: bool,
    running: bool,
}

impl App {
    fn start() -> App {
        let registry = Arc::new(SkillRegistry::discover());
        let turn_events = TurnEvents::new();
        App {
            tabs: vec![Tab::new(0, turn_events.sender(), Arc::clone(&registry))],
            active: 0,
            next_id: 1,
            registry,
            turn_events,
            llm: LlmClient::from_env(),
            tools: {
                let mut tools = ToolRegistry::builder()
                    .add::<OpenFile>()
                    .add::<EditFile>()
                    .add::<WriteFile>()
                    .add::<DeleteFile>()
                    .add_with_ctx::<Fetch>(Arc::new(http_client()))
                    .add::<CurrentDateTime>();
                #[cfg(windows)]
                {
                    tools = tools.add::<Powershell>();
                }
                #[cfg(not(windows))]
                {
                    tools = tools.add::<ShellCommand>();
                }
                tools.build()
            },
            quit_pending: false,
            running: true,
        }
    }

    fn active_tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    fn render(&mut self, frame: &mut Frame) {
        let active = self.active;
        let tabs: Vec<TabInfo> = self
            .tabs
            .iter()
            .map(|tab| TabInfo {
                title: tab.title(),
                streaming: tab.chat.is_streaming(),
            })
            .collect();
        let model_names = self.llm.model_names();
        {
            let tab = &mut self.tabs[active];
            tab.completer.refresh(&tab.input, |source| match source {
                ArgSource::Skills => tab.skills.names(),
                ArgSource::Efforts => self.llm.effort_names(),
                ArgSource::Models => model_names.iter().map(String::as_str).collect(),
            });
        }
        let tabs = TabsBar {
            tabs: &tabs,
            active,
        };
        ui::draw(
            frame,
            &mut self.tabs[active],
            &tabs,
            self.quit_pending,
            &self.llm,
        );
    }

    fn new_tab(&mut self) {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab::new(
            id,
            self.turn_events.sender(),
            Arc::clone(&self.registry),
        ));
        self.active = self.tabs.len() - 1;
    }

    fn close_active(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.turn.cancel(&mut tab.chat);
        }
        self.tabs.remove(self.active);
        if self.tabs.is_empty() {
            self.running = false;
        } else {
            self.active = self.active.min(self.tabs.len() - 1);
        }
    }

    fn on_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        if let Some(action) = TabsBar::on_key(key, self.tabs.len()) {
            match action {
                TabAction::Switch(idx) => self.active = idx,
                TabAction::New => self.new_tab(),
                TabAction::Close => self.close_active(),
            }
            self.quit_pending = false;
            return;
        }
        if self.tabs[self.active].turn.awaiting_approval()
            && !(key.code == KeyCode::Char('c') && ctrl)
        {
            let tools = &self.tools;
            let tab = &mut self.tabs[self.active];
            match key.code {
                KeyCode::Char('y') => tab.turn.decide(true, tools),
                KeyCode::Char('n') => tab.turn.decide(false, tools),
                KeyCode::Char('a') => tab.turn.approve_all(tools),
                KeyCode::Esc => tab.turn.deny_all(tools),
                KeyCode::Up => tab.turn.select_up(),
                KeyCode::Down => tab.turn.select_down(),
                _ => {}
            }
            return;
        }
        {
            let tab = self.active_tab();
            if tab.view.on_selection_key(key, tab.chat.is_streaming()) {
                return;
            }
        }
        if key.code == KeyCode::Char('c') && ctrl {
            let tab = self.active_tab();
            if !tab.input.is_empty() || !tab.pending_images.is_empty() {
                tab.input.clear();
                tab.pending_images.clear();
                tab.rewind = None;
                tab.live_draft = None;
            } else if self.quit_pending {
                self.running = false;
            } else {
                self.quit_pending = true;
            }
            return;
        }
        self.quit_pending = false;
        let streaming = self.active_tab().chat.is_streaming();
        match key.code {
            KeyCode::Esc if streaming => {
                let tab = self.active_tab();
                tab.turn.cancel(&mut tab.chat);
            }
            KeyCode::Esc if self.active_tab().input.history_mode() => {
                self.active_tab().input.cancel_history()
            }
            KeyCode::Esc if self.active_tab().rewind.is_some() => self.active_tab().cancel_rewind(),
            KeyCode::Esc => {
                let tab = self.active_tab();
                tab.completer.dismiss(tab.input.head());
            }
            KeyCode::Enter if alt || ctrl || shift => self.active_tab().input.insert_char('\n'),
            KeyCode::Enter => {
                let waiting_for_arg = {
                    let tab = self.active_tab();
                    tab.completer.accept(&mut tab.input)
                };
                if !waiting_for_arg
                    && let Some(command) = self.tabs[self.active].submit(&self.llm, &self.tools)
                {
                    self.run_command(command);
                }
            }
            KeyCode::Up if alt => self.active_tab().rewind_step(true),
            KeyCode::Down if alt => self.active_tab().rewind_step(false),
            KeyCode::Up | KeyCode::Down => {
                let up = key.code == KeyCode::Up;
                let tab = self.active_tab();
                if tab.completer.current().is_some() {
                    tab.completer.cycle(if up { -1 } else { 1 });
                } else if up {
                    if !tab.input.move_up() {
                        tab.input.history_prev();
                    }
                } else if !tab.input.move_down() {
                    tab.input.history_next();
                }
            }
            KeyCode::Backspace => {
                let tab = self.active_tab();
                if tab.input.text().is_empty() {
                    tab.pending_images.pop();
                } else {
                    tab.input.backspace();
                }
            }
            KeyCode::Delete => self.active_tab().input.delete(),
            KeyCode::Left if ctrl || alt => self.active_tab().input.move_word_left(),
            KeyCode::Right if ctrl || alt => self.active_tab().input.move_word_right(),
            KeyCode::Left => self.active_tab().input.move_left(),
            KeyCode::Right => self.active_tab().input.move_right(),
            KeyCode::Home => self.active_tab().input.line_home(),
            KeyCode::End => self.active_tab().input.line_end(),
            KeyCode::Tab => {
                let tab = self.active_tab();
                tab.completer.accept(&mut tab.input);
            }
            KeyCode::Char('z') if ctrl => self.active_tab().undo_rewind(),
            KeyCode::Char('w') if ctrl => self.active_tab().input.delete_word_left(),
            KeyCode::Char('v') | KeyCode::Char('p') if ctrl => self.active_tab().paste_image(),
            KeyCode::PageUp => self.active_tab().view.page_up(),
            KeyCode::PageDown => self.active_tab().view.page_down(),
            KeyCode::Char(c)
                if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT =>
            {
                self.active_tab().input.insert_char(c);
            }
            _ => {}
        }
    }

    fn run_command(&mut self, command: Command) {
        match command {
            Command::Quit => self.running = false,
            Command::Close => self.close_active(),
            Command::Clear => self.active_tab().clear(),
            Command::Skills => {
                let tab = self.active_tab();
                if tab.skills.has_skills() {
                    tab.chat.push_developer(tab.skills.listing());
                } else {
                    tab.chat.notice(tab.skills.empty_listing());
                }
                for diagnostic in tab.skills.diagnostics() {
                    tab.chat.notice(diagnostic.clone());
                }
            }
            Command::ActivateSkill(Some(name)) => {
                let tab = self.active_tab();
                match tab.skills.activate(&name, &mut tab.active_skills) {
                    Ok(content) => tab.chat.push_developer(content),
                    Err(e) => tab.chat.notice(e.to_string()),
                }
            }
            Command::ActivateSkill(None) => self
                .active_tab()
                .chat
                .notice("usage: /skill <name>".to_string()),
            Command::Effort(name) => self.set_effort(name),
            Command::Model(name) => self.set_model(name),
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
            None => format!("model: {}; set with {usage}", self.llm.model()),
            Some(name) => {
                if self.llm.set_model(&name) {
                    let active = self.active;
                    self.tabs[active].turn.load_model_info(&self.llm);
                    format!("model: {name}; effort reset to max")
                } else {
                    format!("unknown model: {name}; use {usage}")
                }
            }
        };
        self.active_tab().chat.notice(notice);
    }

    fn set_effort(&mut self, name: Option<String>) {
        let usage = format!("/effort <{}>", self.llm.effort_names().join("|"));
        let notice = match name {
            None => format!("effort: {}; set with {usage}", self.llm.effort_label()),
            Some(name) => match self.llm.set_effort(&name) {
                Ok(label) => format!("effort: {label}"),
                Err(EffortError::Unknown) => format!("unknown level: {name}; use {usage}"),
                Err(EffortError::Unsupported(label)) => {
                    format!("{} does not support {label}; use {usage}", self.llm.model())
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
                self.active_tab().input.insert_str(&text);
                true
            }
            Some(Ok(Event::Mouse(mouse))) => {
                let tab = self.active_tab();
                tab.view.on_mouse(mouse, tab.chat.messages())
            }
            Some(Ok(Event::Resize(..))) => true,
            Some(Err(_)) | None => {
                self.running = false;
                false
            }
            _ => false,
        }
    }

    fn on_turn_event(&mut self, tagged: TaggedEvent) {
        let (tabs, llm, tools) = (&mut self.tabs, &mut self.llm, &self.tools);
        let Some(tab) = tabs.iter_mut().find(|tab| tab.id == tagged.id) else {
            return;
        };
        tab.turn.on_event(tagged, &mut tab.chat, llm, tools);
    }

    async fn run(&mut self, terminal: &mut DefaultTerminal) -> io::Result<()> {
        if let Some(tab) = self.tabs.first_mut() {
            tab.turn.load_model_info(&self.llm);
        }
        let mut term_events = EventStream::new();
        let mut dirty = true;
        while self.running {
            if dirty {
                terminal.draw(|frame| self.render(frame))?;
            }
            dirty = tokio::select! {
                term_event = term_events.next() => self.on_terminal_event(term_event),
                turn_event = self.turn_events.recv() => {
                    let mut next = turn_event;
                    while let Some(tagged) = next {
                        self.on_turn_event(tagged);
                        next = self.turn_events.try_recv();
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
