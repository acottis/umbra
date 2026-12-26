mod chat;
mod client;
mod clipboard;
mod command;
mod input;
mod skills;
mod tool;
mod turn;
mod ui;

use std::io;

use chat::{Chat, Image, Message, Role};
use client::{EffortError, LlmClient};
use command::{ArgSource, Command, Completer};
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
use tool::ToolRegistry;
use turn::Turn;
use ui::{ConversationView, Screen};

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
    chat: Chat,
    input: InputEditor,
    view: ConversationView,
    completer: Completer,
    llm: LlmClient,
    skills: SkillRegistry,
    tools: ToolRegistry,
    turn: Turn,
    pending_images: Vec<Image>,
    rewind: Option<usize>,
    live_draft: Option<(String, Vec<Image>)>,
    undone: Option<(usize, Vec<Message>)>,
    quit_pending: bool,
    running: bool,
}

fn push_skills_listing(chat: &mut Chat, skills: &SkillRegistry, inject: bool) {
    if !skills.has_skills() {
        chat.notice(skills.empty_listing());
    } else if inject {
        chat.push_message(Role::Developer, skills.listing(), Vec::new());
    } else {
        chat.notice(skills.listing());
    }
    for diagnostic in skills.diagnostics() {
        chat.notice(diagnostic.clone());
    }
}

impl App {
    fn start() -> App {
        let mut chat = Chat::default();
        let skills = SkillRegistry::discover();
        push_skills_listing(&mut chat, &skills, true);
        App {
            chat,
            input: InputEditor::default(),
            view: ConversationView::default(),
            completer: Completer::default(),
            llm: LlmClient::from_env(),
            skills,
            tools: ToolRegistry::new(),
            turn: Turn::new(),
            pending_images: Vec::new(),
            rewind: None,
            live_draft: None,
            undone: None,
            quit_pending: false,
            running: true,
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        let (skills, llm) = (&self.skills, &self.llm);
        self.completer.refresh(&self.input, |source| match source {
            ArgSource::Skills => skills.names(),
            ArgSource::Efforts => llm.effort_names(),
        });
        ui::draw(
            frame,
            &mut self.view,
            Screen {
                messages: self.chat.messages(),
                input: self.input.text(),
                cursor: self.input.cursor(),
                pending: &self.pending_images,
                quit_pending: self.quit_pending,
                rewind: self.rewind,
                popup: self.completer.current(),
            },
        );
    }

    fn on_key(&mut self, key: KeyEvent) {
        if self.view.has_selection() {
            match key.code {
                KeyCode::Char('y') if key.modifiers.is_empty() => {
                    self.view.copy_selection();
                    return;
                }
                KeyCode::Esc if !self.chat.is_streaming() => {
                    self.view.clear_selection();
                    return;
                }
                _ => self.view.clear_selection(),
            }
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if !self.input.is_empty() || !self.pending_images.is_empty() {
                self.input.clear();
                self.pending_images.clear();
                self.rewind = None;
                self.live_draft = None;
            } else if self.quit_pending {
                self.running = false;
            } else {
                self.quit_pending = true;
            }
            return;
        }
        self.quit_pending = false;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc if self.chat.is_streaming() => self.turn.cancel(&mut self.chat),
            KeyCode::Esc if self.input.history_mode() => self.input.cancel_history(),
            KeyCode::Esc if self.rewind.is_some() => self.cancel_rewind(),
            KeyCode::Esc => self.completer.dismiss(self.input.head()),
            KeyCode::Enter if alt || ctrl || key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.input.insert_char('\n')
            }
            KeyCode::Enter => self.submit(),
            KeyCode::Up if alt => self.rewind_step(true),
            KeyCode::Down if alt => self.rewind_step(false),
            KeyCode::Up | KeyCode::Down => {
                let up = key.code == KeyCode::Up;
                let browsing = self.input.history_mode();
                if up && (browsing || !(self.input.move_up() || self.completer.cycle(-1))) {
                    self.input.history_prev();
                } else if !up && (browsing || !(self.input.move_down() || self.completer.cycle(1)))
                {
                    self.input.history_next();
                }
            }
            KeyCode::Backspace => {
                if self.input.text().is_empty() {
                    self.pending_images.pop();
                } else {
                    self.input.backspace();
                }
            }
            KeyCode::Delete => self.input.delete(),
            KeyCode::Left if ctrl || alt => self.input.move_word_left(),
            KeyCode::Right if ctrl || alt => self.input.move_word_right(),
            KeyCode::Left => self.input.move_left(),
            KeyCode::Right => self.input.move_right(),
            KeyCode::Home => self.input.line_home(),
            KeyCode::End => self.input.line_end(),
            KeyCode::Tab => self.completer.accept(&mut self.input),
            KeyCode::Char('z') if ctrl => self.undo_rewind(),
            KeyCode::Char('w') if ctrl => self.input.delete_word_left(),
            KeyCode::Char('v') | KeyCode::Char('p') if ctrl => self.paste_image(),
            KeyCode::PageUp => self.view.page_up(),
            KeyCode::PageDown => self.view.page_down(),
            KeyCode::Char(c)
                if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT =>
            {
                self.input.insert_char(c);
            }
            _ => {}
        }
    }

    fn submit(&mut self) {
        let text = self.input.text().trim().to_string();
        let command = command::parse(&text);
        if (text.is_empty() && self.pending_images.is_empty())
            || (self.chat.is_streaming() && command.is_none())
        {
            return;
        }
        self.input.commit(&text);
        match command {
            Some(command) => self.run_command(command),
            None => {
                self.undone = None;
                if let Some(idx) = self.rewind.take()
                    && idx <= self.chat.messages().len()
                {
                    if self.chat.messages()[idx..]
                        .iter()
                        .any(|m| matches!(m, Message::Chat(m) if m.role == Role::Developer))
                    {
                        self.skills.reset_activations();
                    }
                    self.undone = Some((idx, self.chat.drain_from(idx)));
                    self.live_draft = None;
                    self.view = ConversationView::default();
                }
                let images = std::mem::take(&mut self.pending_images);
                self.chat.push_message(Role::User, text, images);
                self.turn.start(&mut self.chat, &self.llm, &self.tools);
            }
        }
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
        self.view.to_bottom();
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

    fn run_command(&mut self, command: Command) {
        match command {
            Command::Quit => self.running = false,
            Command::Clear => {
                self.turn.cancel(&mut self.chat);
                self.chat.clear();
                self.pending_images.clear();
                self.rewind = None;
                self.live_draft = None;
                self.undone = None;
                self.view = ConversationView::default();
                self.skills.reset_activations();
                push_skills_listing(&mut self.chat, &self.skills, true);
            }
            Command::ListSkills => push_skills_listing(&mut self.chat, &self.skills, false),
            Command::ActivateSkill(Some(name)) => match self.skills.activate(&name) {
                Ok(content) => self.chat.push_message(Role::Developer, content, Vec::new()),
                Err(e) => self.chat.notice(e.to_string()),
            },
            Command::ActivateSkill(None) => self.chat.notice("usage: /skill <name>".to_string()),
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
        self.chat.notice(notice);
    }

    fn on_terminal_event(&mut self, event: Option<io::Result<Event>>) -> bool {
        match event {
            Some(Ok(Event::Key(key))) if key.kind == KeyEventKind::Press => {
                self.on_key(key);
                true
            }
            Some(Ok(Event::Paste(text))) => {
                self.input.insert_str(&text);
                true
            }
            Some(Ok(Event::Mouse(mouse))) => self.view.on_mouse(mouse, self.chat.messages()),
            Some(Ok(Event::Resize(..))) => true,
            Some(Err(_)) | None => {
                self.running = false;
                false
            }
            _ => false,
        }
    }

    async fn run(&mut self, terminal: &mut DefaultTerminal) -> io::Result<()> {
        self.turn.load_supported_efforts(&self.llm);
        let mut term_events = EventStream::new();
        let mut dirty = true;
        while self.running {
            if dirty {
                terminal.draw(|frame| self.render(frame))?;
            }

            dirty = tokio::select! {
                term_event = term_events.next() => self.on_terminal_event(term_event),
                event = self.turn.next_event() => {
                    let mut next = event;
                    while let Some(event) = next {
                        self.turn.on_event(
                            event,
                            &mut self.chat,
                            &mut self.llm,
                            &self.tools,
                            &mut self.skills,
                        );
                        next = self.turn.try_next_event();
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
