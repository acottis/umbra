mod builtins;
mod chat;
mod client;
mod clipboard;
mod command;
mod input;
mod skills;
mod turn;
mod ui;

use std::collections::BTreeSet;
use std::io;
use std::sync::Arc;

#[cfg(windows)]
use builtins::Powershell;
#[cfg(not(windows))]
use builtins::ShellCommand;
use builtins::{CurrentDateTime, DeleteFile, EditFile, Fetch, OpenFile, WriteFile};
use chat::{Chat, Image, Message, Role};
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
use input::InputEditor;
use ratatui::{DefaultTerminal, Frame};
use skills::SkillRegistry;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tools::ToolRegistry;
use turn::{TaggedEvent, Turn};
use ui::{Completer, ConversationView, InputBoxState, TabAction, TabInfo, TabsBar};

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

struct Tab {
    id: u64,
    chat: Chat,
    input: InputEditor,
    input_state: InputBoxState,
    view: ConversationView,
    completer: Completer,
    turn: Turn,
    pending_images: Vec<Image>,
    rewind: Option<usize>,
    live_draft: Option<(String, Vec<Image>)>,
    undone: Option<(usize, Vec<Message>)>,
    skills: Arc<SkillRegistry>,
    active_skills: BTreeSet<String>,
}

impl Tab {
    fn new(id: u64, tx: UnboundedSender<TaggedEvent>, registry: Arc<SkillRegistry>) -> Tab {
        Tab {
            id,
            chat: Chat::default(),
            input: InputEditor::default(),
            input_state: InputBoxState::default(),
            view: ConversationView::default(),
            completer: Completer::default(),
            turn: Turn::new(id, tx),
            pending_images: Vec::new(),
            rewind: None,
            live_draft: None,
            undone: None,
            skills: Arc::clone(&registry),
            active_skills: BTreeSet::new(),
        }
    }

    fn title(&self) -> String {
        for message in self.chat.messages() {
            if let Message::Chat(m) = message
                && m.role == Role::User
            {
                let first = m.text.lines().next().unwrap_or("").trim();
                if !first.is_empty() {
                    return first.chars().take(28).collect();
                }
            }
        }
        "New chat".to_string()
    }

    fn clear(&mut self) {
        self.turn.cancel(&mut self.chat);
        self.chat.clear();
        self.pending_images.clear();
        self.rewind = None;
        self.live_draft = None;
        self.undone = None;
        self.view = ConversationView::default();
        self.active_skills.clear();
    }

    fn submit(&mut self, llm: &LlmClient, tools: &ToolRegistry) -> Option<Command> {
        let text = self.input.text().trim().to_string();
        let command = command::parse(&text);
        if (text.is_empty() && self.pending_images.is_empty())
            || (self.chat.is_streaming() && command.is_none())
        {
            return None;
        }
        self.input.commit(&text);
        if let Some(command) = command {
            return Some(command);
        }
        self.undone = None;
        if let Some(idx) = self.rewind.take()
            && idx <= self.chat.messages().len()
        {
            if self.chat.messages()[idx..]
                .iter()
                .any(|m| matches!(m, Message::Chat(m) if m.role == Role::Developer))
            {
                self.active_skills.clear();
            }
            self.undone = Some((idx, self.chat.drain_from(idx)));
            self.turn.clear_context_used();
            self.live_draft = None;
            self.view = ConversationView::default();
        }
        let images = std::mem::take(&mut self.pending_images);
        self.chat.push_user(text, images);
        self.turn.start(&mut self.chat, llm, tools);
        None
    }

    fn rewind_step(&mut self, back: bool) {
        if self.chat.is_streaming() {
            return;
        }
        let users: Vec<usize> = self
            .chat
            .messages()
            .iter()
            .enumerate()
            .filter_map(|(i, m)| matches!(m, Message::Chat(m) if m.role == Role::User).then_some(i))
            .collect();
        let target = match self.rewind {
            Some(current) if back => users.iter().rev().copied().find(|&i| i < current),
            Some(current) => users.iter().copied().find(|&i| i > current),
            None if back => users.last().copied(),
            _ => None,
        };
        let Some(target) = target else {
            if !back && self.rewind.is_some() {
                self.cancel_rewind();
            }
            return;
        };
        if self.rewind.is_none() {
            self.live_draft = Some((
                self.input.text().to_string(),
                std::mem::take(&mut self.pending_images),
            ));
        }
        let Message::Chat(message) = &self.chat.messages()[target] else {
            return;
        };
        let text = message.text.clone();
        let images = message.images.clone();
        self.input.load(text);
        self.pending_images = images;
        self.rewind = Some(target);
        self.view.scroll_to_message(target);
    }

    fn cancel_rewind(&mut self) {
        if let Some((text, images)) = self.live_draft.take() {
            self.input.load(text);
            self.pending_images = images;
        }
        self.rewind = None;
        self.view.scroll_to_bottom();
    }

    fn undo_rewind(&mut self) {
        if self.rewind.is_some() {
            return;
        }
        let Some((idx, tail)) = self.undone.take() else {
            return;
        };
        self.turn.cancel(&mut self.chat);
        self.chat.truncate(idx);
        self.chat.extend(tail);
        self.view = ConversationView::default();
    }

    fn paste_image(&mut self) {
        match clipboard::image() {
            Some(image) => self.pending_images.push(image),
            None => self.chat.notice("no image in clipboard".to_string()),
        }
    }
}

struct App {
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    registry: Arc<SkillRegistry>,
    tx: UnboundedSender<TaggedEvent>,
    rx: UnboundedReceiver<TaggedEvent>,
    llm: LlmClient,
    tools: ToolRegistry,
    quit_pending: bool,
    running: bool,
}

impl App {
    fn start() -> App {
        let registry = Arc::new(SkillRegistry::discover());
        let (tx, rx) = unbounded_channel();
        App {
            tabs: vec![Tab::new(0, tx.clone(), Arc::clone(&registry))],
            active: 0,
            next_id: 1,
            registry,
            tx,
            rx,
            llm: LlmClient::from_env(),
            tools: {
                let mut tools = ToolRegistry::builder()
                    .add::<OpenFile>()
                    .add::<EditFile>()
                    .add::<WriteFile>()
                    .add::<DeleteFile>()
                    .add::<Fetch>()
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
        {
            let tab = &mut self.tabs[active];
            tab.completer.refresh(&tab.input, |source| match source {
                ArgSource::Skills => tab.skills.names(),
                ArgSource::Efforts => self.llm.effort_names(),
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
            self.llm.context_window(),
        );
    }

    fn new_tab(&mut self) {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs
            .push(Tab::new(id, self.tx.clone(), Arc::clone(&self.registry)));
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
                if let Some(command) = self.tabs[self.active].submit(&self.llm, &self.tools) {
                    self.run_command(command);
                }
            }
            KeyCode::Up if alt => self.active_tab().rewind_step(true),
            KeyCode::Down if alt => self.active_tab().rewind_step(false),
            KeyCode::Up | KeyCode::Down => {
                let up = key.code == KeyCode::Up;
                let tab = self.active_tab();
                let browsing = tab.input.history_mode();
                if up && (browsing || !(tab.input.move_up() || tab.completer.cycle(-1))) {
                    tab.input.history_prev();
                } else if !up && (browsing || !(tab.input.move_down() || tab.completer.cycle(1))) {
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
            Command::Reasoning(name) => self.set_reasoning(name),
        }
    }

    fn set_reasoning(&mut self, name: Option<String>) {
        let usage = format!("/reasoning <{}>", self.llm.effort_names().join("|"));
        let notice = match name {
            None => format!(
                "reasoning effort: {}; set with {usage}",
                self.llm.effort_label()
            ),
            Some(name) => match self.llm.set_effort(&name) {
                Ok(label) => format!("reasoning effort: {label}"),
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
                turn_event = self.rx.recv() => {
                    let mut next = turn_event;
                    while let Some(tagged) = next {
                        self.on_turn_event(tagged);
                        next = self.rx.try_recv().ok();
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
