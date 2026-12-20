mod chat;
mod client;
mod skills;
mod tool;
mod ui;

use std::io;

use chat::{
    COMMANDS, Chat, CompletionSource, KeyOutcome, Message, Role, ToolCall, command_sources,
};
use client::{
    Config, LlmClient, ModelEvent, effort_label, effort_names, effort_usage, parse_effort,
};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, KeyboardEnhancementFlags,
    MouseButton, MouseEvent, MouseEventKind, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use futures::StreamExt;
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout, Position, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph},
};
use skills::SkillRegistry;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;
use tool::ToolRegistry;
use ui::{
    Conversation, ConversationView, Selection, copy_to_clipboard, input_rows, input_view,
    update_selection,
};
use unicode_width::UnicodeWidthStr;

const WHEEL_LINES: u16 = 3;
const CHROME_ROWS: u16 = 5;
const INPUT_BORDER_ROWS: u16 = 2;

struct MouseCapture;

impl MouseCapture {
    fn new() -> io::Result<Self> {
        execute!(
            io::stdout(),
            EnableMouseCapture,
            EnableBracketedPaste,
            PushKeyboardEnhancementFlags(
                KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                    | KeyboardEnhancementFlags::REPORT_EVENT_TYPES
            )
        )?;
        Ok(MouseCapture)
    }
}

impl Drop for MouseCapture {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            PopKeyboardEnhancementFlags,
            DisableMouseCapture,
            DisableBracketedPaste
        );
    }
}

struct Completion {
    word_start: usize,
    matches: Vec<String>,
    selected: usize,
    append_space: bool,
}

struct App {
    chat: Chat,
    view: ConversationView,
    llm: LlmClient,
    skills: SkillRegistry,
    tools: ToolRegistry,
    pending_tools: Vec<ToolCall>,
    completion: Option<Completion>,
    completion_head: Option<String>,
    completion_dismissed: Option<String>,
    event_tx: UnboundedSender<ModelEvent>,
    event_rx: tokio::sync::mpsc::UnboundedReceiver<ModelEvent>,
    stream_handle: Option<JoinHandle<()>>,
    conv_area: Rect,
    conv_rows: Vec<String>,
    selection: Option<Selection>,
    dragging: bool,
    drag_origin: Option<Position>,
    term_height: u16,
    running: bool,
}

fn push_skills_listing(chat: &mut Chat, skills: &SkillRegistry, inject: bool) {
    let listing = if skills.has_skills() {
        skills.listing()
    } else {
        skills.empty_listing()
    };
    if inject && skills.has_skills() {
        chat.push_message(Role::Developer, listing);
    } else {
        chat.push(Message::Notice(listing));
    }
    for diagnostic in skills.diagnostics() {
        chat.push(Message::Notice(diagnostic.clone()));
    }
}

impl App {
    fn start() -> App {
        let (event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel();
        let llm = LlmClient::new(Config::from_env());
        let term_height = crossterm::terminal::size().map(|(_, h)| h).unwrap_or(24);
        let mut chat = Chat::default();
        let skills = SkillRegistry::discover();
        push_skills_listing(&mut chat, &skills, true);
        App {
            chat,
            view: ConversationView::default(),
            llm,
            skills,
            tools: ToolRegistry::new(),
            pending_tools: Vec::new(),
            completion: None,
            completion_head: None,
            completion_dismissed: None,
            event_tx,
            event_rx,
            stream_handle: None,
            conv_area: Rect::default(),
            conv_rows: Vec::new(),
            selection: None,
            dragging: false,
            drag_origin: None,
            term_height,
            running: true,
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        let inner = frame.area();

        let input_width = inner.width.saturating_sub(2) as usize;
        let terminal_height = inner.height.max(3);
        let rows = input_rows(&self.chat.input, input_width)
            .max(1)
            .min(terminal_height as usize) as u16;
        let input_height = (rows + INPUT_BORDER_ROWS).min(terminal_height);
        let [conv_area, input_area] =
            Layout::vertical([Constraint::Min(1), Constraint::Length(input_height)]).areas(inner);
        self.conv_area = conv_area;

        self.view.sync(&self.chat.messages, conv_area.width);
        self.chat
            .clamp_scroll(self.view.total_rows, conv_area.height);
        let scroll = self.chat.scroll;
        frame.render_widget(
            Conversation {
                lines: &self.view.lines,
                rows: &self.view.row_counts,
                scroll,
            },
            conv_area,
        );
        if let Some(selection) = self.selection {
            self.conv_rows = update_selection(frame.buffer_mut(), conv_area, &selection);
        } else {
            self.conv_rows.clear();
        }

        self.refresh_completion();
        if let Some(completion) = &self.completion {
            self.render_completion(frame, conv_area, completion);
        }

        let input_block = if self.chat.quit_pending {
            Block::bordered().title(" (press ctrl+c again to quit) ")
        } else if self.selection.is_some() {
            Block::bordered().title(" (y or right-click: copy, esc: clear) ")
        } else {
            Block::bordered()
        };
        frame.render_widget(&input_block, input_area);
        let input_inner = input_block.inner(input_area);
        if input_inner.width == 0 || input_inner.height == 0 {
            return;
        }

        let (input_lines, cursor_row, cursor_col) = input_view(
            &self.chat.input,
            self.chat.cursor,
            input_inner.width as usize,
            input_inner.height as usize,
        );
        frame.render_widget(Paragraph::new(input_lines), input_inner);
        frame.set_cursor_position(Position::new(
            input_inner.x + cursor_col,
            input_inner.y + cursor_row,
        ));
    }

    fn render_completion(&self, frame: &mut Frame, conv_area: Rect, completion: &Completion) {
        let cap = completion
            .matches
            .len()
            .min(conv_area.height.saturating_sub(2) as usize);
        if cap == 0 {
            return;
        }
        let start = if completion.selected >= cap {
            completion.selected + 1 - cap
        } else {
            0
        };
        let visible = &completion.matches[start..start + cap];
        let width = visible
            .iter()
            .map(|m| m.width() + 4)
            .max()
            .expect("visible is non-empty")
            .min(conv_area.width as usize) as u16;
        let height = (cap + 2) as u16;
        let area = Rect {
            x: conv_area.x,
            y: conv_area.bottom().saturating_sub(height),
            width,
            height,
        };
        let lines: Vec<Line> = visible
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let text = format!(" {m} ");
                if start + i == completion.selected {
                    Line::from(Span::styled(
                        text,
                        Style::default().bg(Color::DarkGray).bold(),
                    ))
                } else {
                    Line::from(Span::raw(text))
                }
            })
            .collect();
        frame.render_widget(Paragraph::new(lines).block(Block::bordered()), area);
    }

    fn cancel_stream(&mut self) {
        self.pending_tools.clear();
        if let Some(handle) = self.stream_handle.take() {
            handle.abort();
        }
        self.chat.streaming = false;
    }

    fn spawn_stream(&mut self) {
        self.stream_handle = Some(self.llm.stream(
            &self.chat.messages,
            self.tools.definitions(),
            self.event_tx.clone(),
        ));
    }

    fn on_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        if self.selection.is_some() {
            match key.code {
                KeyCode::Char('y') if key.modifiers.is_empty() => {
                    self.copy_selection();
                    return;
                }
                KeyCode::Esc if !self.chat.streaming => {
                    self.selection = None;
                    return;
                }
                _ => self.selection = None,
            }
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if !self.chat.input.is_empty() {
                self.chat.reset_input();
            } else if self.chat.quit_pending {
                self.running = false;
            } else {
                self.chat.quit_pending = true;
            }
            return;
        }
        self.chat.quit_pending = false;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let page = self.term_height.saturating_sub(CHROME_ROWS).max(1);
        match key.code {
            KeyCode::Esc if self.chat.streaming => self.cancel_stream(),
            KeyCode::Esc if self.chat.history_mode() => self.chat.cancel_history(),
            KeyCode::Esc => {
                self.completion_dismissed = Some(self.chat.head().to_string());
                self.completion = None;
            }
            KeyCode::Enter if alt || ctrl || key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.chat.insert_char('\n')
            }
            KeyCode::Enter => {
                let outcome = self.chat.send();
                self.apply_outcome(outcome);
            }
            KeyCode::Up | KeyCode::Down => {
                let up = key.code == KeyCode::Up;
                let moved = if self.chat.history_mode() {
                    false
                } else if up {
                    self.chat.move_up()
                } else {
                    self.chat.move_down()
                };
                if !moved {
                    let delta = if up { -1 } else { 1 };
                    if self.chat.history_mode() || !self.cycle_completion(delta) {
                        if delta < 0 {
                            self.chat.history_prev();
                        } else {
                            self.chat.history_next();
                        }
                    }
                }
            }
            KeyCode::Backspace => self.chat.backspace(),
            KeyCode::Delete => self.chat.delete(),
            KeyCode::Left if ctrl || alt => self.chat.move_word_left(),
            KeyCode::Right if ctrl || alt => self.chat.move_word_right(),
            KeyCode::Left => self.chat.move_left(),
            KeyCode::Right => self.chat.move_right(),
            KeyCode::Home => self.chat.line_home(),
            KeyCode::End => self.chat.line_end(),
            KeyCode::Tab => self.complete_input(),
            KeyCode::Char('w') if ctrl => self.chat.delete_word_left(),
            KeyCode::PageUp => self.chat.scroll_up(page),
            KeyCode::PageDown => self.chat.scroll_down(page),
            KeyCode::Char(c)
                if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT =>
            {
                self.chat.insert_char(c);
            }
            _ => {}
        }
    }

    fn apply_outcome(&mut self, outcome: KeyOutcome) {
        match outcome {
            KeyOutcome::Continue => {}
            KeyOutcome::Quit => self.running = false,
            KeyOutcome::Cleared => {
                self.cancel_stream();
                self.skills.reset_activations();
                push_skills_listing(&mut self.chat, &self.skills, true);
            }
            KeyOutcome::ListSkills => {
                push_skills_listing(&mut self.chat, &self.skills, false);
            }
            KeyOutcome::Skill(name) => {
                let text = self.skills.activate(&name);
                self.chat.push_message(Role::Developer, text);
            }
            KeyOutcome::Reasoning(name) => self.set_reasoning(name),
            KeyOutcome::Send => self.spawn_stream(),
        }
    }

    fn set_reasoning(&mut self, name: Option<String>) {
        let usage = effort_usage(self.llm.supported());
        let Some(name) = name else {
            let current = self
                .llm
                .effort()
                .map_or("server default", |effort| effort_label(&effort));
            self.chat.push(Message::Notice(format!(
                "reasoning effort: {current}; set with {usage}"
            )));
            return;
        };
        let Some(effort) = parse_effort(&name) else {
            self.chat
                .push(Message::Notice(format!("unknown level: {name}; use {usage}")));
            return;
        };
        if !self.llm.supports(&effort) {
            let label = effort_label(&effort);
            self.chat.push(Message::Notice(format!(
                "{} does not support {label}; use {usage}",
                self.llm.model()
            )));
            return;
        }
        let label = effort_label(&effort);
        self.llm.set_effort(effort);
        self.chat
            .push(Message::Notice(format!("reasoning effort: {label}")));
    }

    fn refresh_completion(&mut self) {
        let head = self.chat.head();
        if self.chat.history_mode() || self.completion_dismissed.as_deref() == Some(head) {
            self.completion = None;
            self.completion_head = None;
            return;
        }
        if self.completion_head.as_deref() != Some(head) {
            self.completion = self.compute_completion();
            self.completion_head = Some(head.to_string());
        }
    }

    fn compute_completion(&self) -> Option<Completion> {
        let head = self.chat.head();
        let word_start = self.chat.word_start();
        let word = &head[word_start..];
        let prefix = &head[..word_start];
        let words: Vec<&str> = prefix.split_whitespace().collect();
        let command = words.first().copied();
        let words_before = words.len();
        if command.is_none() && !word.starts_with('/') {
            return None;
        }
        let needle = word.to_lowercase();
        let mut candidates: Vec<&str> = match command {
            None => COMMANDS.iter().map(|(name, _)| *name).collect(),
            Some(name) => match command_sources(name).get(words_before - 1) {
                Some(CompletionSource::Skills) => self.skills.names(),
                Some(CompletionSource::Efforts) => effort_names(self.llm.supported()),
                None => Vec::new(),
            },
        };
        candidates.sort();
        let matches: Vec<String> = candidates
            .into_iter()
            .filter(|candidate| candidate.to_lowercase().starts_with(&needle))
            .map(String::from)
            .collect();
        if matches.is_empty() {
            return None;
        }
        let selected = matches
            .iter()
            .position(|m| m.to_lowercase() == needle)
            .unwrap_or(0);
        let append_space = command_sources(command.unwrap_or(matches[selected].as_str()))
            .get(words_before)
            .is_some();
        Some(Completion {
            word_start,
            matches,
            selected,
            append_space,
        })
    }

    fn cycle_completion(&mut self, delta: isize) -> bool {
        let Some(completion) = &mut self.completion else {
            return false;
        };
        let len = completion.matches.len() as isize;
        let next = (completion.selected as isize + delta).rem_euclid(len);
        completion.selected = next as usize;
        true
    }

    fn complete_input(&mut self) {
        let Some(completion) = &self.completion else {
            return;
        };
        let word_start = completion.word_start;
        let replacement = completion.matches[completion.selected].clone();
        let append_space = completion.append_space;
        self.chat.replace_word(word_start, &replacement);
        if append_space {
            self.chat.insert_char(' ');
        }
        self.completion_head = None;
        self.refresh_completion();
    }

    fn on_mouse(&mut self, mouse: MouseEvent) {
        let over_conversation = self
            .conv_area
            .contains(Position::new(mouse.column, mouse.row));
        match mouse.kind {
            MouseEventKind::ScrollUp if over_conversation => {
                self.selection = None;
                self.chat.scroll_up(WHEEL_LINES);
            }
            MouseEventKind::ScrollDown if over_conversation => {
                self.selection = None;
                self.chat.scroll_down(WHEEL_LINES);
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let pos = self.conv_position(mouse.column, mouse.row);
                self.dragging = over_conversation;
                self.drag_origin = over_conversation.then_some(pos);
                self.selection = over_conversation.then_some(Selection::new(pos));
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging => {
                self.drag_origin = None;
                let pos = self.conv_position(mouse.column, mouse.row);
                if let Some(sel) = &mut self.selection {
                    sel.drag_to(pos);
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.dragging = false;
                if let Some(origin) = self.drag_origin.take() {
                    let pos = self.conv_position(mouse.column, mouse.row);
                    if over_conversation && origin == pos {
                        let row = pos.y as usize + self.chat.scroll as usize;
                        if let Some(index) = self.view.message_at(row)
                            && matches!(
                                self.chat.messages.get(index),
                                Some(Message::ToolOutput(..) | Message::Thinking(..))
                            )
                        {
                            self.chat.toggle_expanded(index);
                            self.view.invalidate();
                            self.selection = None;
                        }
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Right) if self.selection.is_some() => {
                self.copy_selection();
            }
            _ => {}
        }
    }

    fn conv_position(&self, column: u16, row: u16) -> Position {
        let area = self.conv_area;
        Position::new(
            column
                .saturating_sub(area.x)
                .min(area.width.saturating_sub(1)),
            row.saturating_sub(area.y)
                .min(area.height.saturating_sub(1)),
        )
    }

    fn copy_selection(&mut self) {
        let Some(sel) = self.selection.take() else {
            return;
        };
        let text = sel.text(&self.conv_rows);
        if !text.is_empty() {
            copy_to_clipboard(&text);
        }
    }

    fn on_model_event(&mut self, event: ModelEvent) {
        match event {
            ModelEvent::Delta(s) => self.chat.append_delta(&s),
            ModelEvent::ReasoningDelta { item_id, text } => {
                self.chat.append_thinking(&item_id, &text)
            }
            ModelEvent::ToolCall(call) => self.pending_tools.push(call),
            ModelEvent::Done => self.finish_turn(),
            ModelEvent::Error(s) => {
                self.pending_tools.clear();
                self.chat.set_error(&s);
            }
        }
    }

    fn finish_turn(&mut self) {
        self.chat.streaming = false;
        if self.pending_tools.is_empty() {
            return;
        }
        for call in std::mem::take(&mut self.pending_tools) {
            let output = self
                .tools
                .execute(&call.name, &call.arguments, &mut self.skills);
            self.chat.record_tool_call(call, output);
        }
        self.chat.start_turn();
        self.spawn_stream();
    }

    fn on_terminal_event(&mut self, event: Option<io::Result<Event>>) {
        match event {
            Some(Ok(Event::Key(key))) => self.on_key(key),
            Some(Ok(Event::Paste(text))) => self.chat.insert_str(&text),
            Some(Ok(Event::Mouse(mouse))) => self.on_mouse(mouse),
            Some(Ok(Event::Resize(_, height))) => self.term_height = height,
            Some(Err(_)) | None => self.running = false,
            _ => {}
        }
    }

    async fn run(&mut self, terminal: &mut DefaultTerminal) -> io::Result<()> {
        self.llm.load_supported_efforts().await;
        let mut events = EventStream::new();
        while self.running {
            terminal.draw(|frame| self.render(frame))?;

            tokio::select! {
                event = events.next() => self.on_terminal_event(event),
                event = self.event_rx.recv() => {
                    if let Some(event) = event {
                        self.on_model_event(event);
                    }
                }
            }
        }
        Ok(())
    }
}

fn main() -> io::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut app = App::start();
    ratatui::run(|terminal| {
        let _mouse_capture = MouseCapture::new()?;
        rt.block_on(app.run(terminal))
    })
}
