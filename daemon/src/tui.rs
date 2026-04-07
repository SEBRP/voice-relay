use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, Cell, Row, Table};
use ratatui::DefaultTerminal;
use tokio::sync::mpsc;
use tracing::Level;

use multi_server_common::log_buffer::{LogBuffer, LogEntry};
use multi_server_common::tui as shared_tui;

use crate::server::{PeerInfo, ServerEvent};

const MAX_LOG_LINES: usize = 1000;
const TICK_RATE: Duration = Duration::from_millis(250);

// -- Panel focus ---------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Panel {
    Connections,
    Logs,
}

impl Panel {
    fn next(self) -> Self {
        match self {
            Panel::Connections => Panel::Logs,
            Panel::Logs => Panel::Connections,
        }
    }
}

// -- TUI state -----------------------------------------------------------------

pub struct Tui {
    rx: mpsc::UnboundedReceiver<ServerEvent>,
    log_buffer: LogBuffer,
    peers: Vec<PeerInfo>,
    logs: VecDeque<LogEntry>,
    log_level: Level,
    log_scroll: usize,
    auto_scroll: bool,
    focused: Panel,
    should_quit: bool,
}

impl Tui {
    pub fn new(rx: mpsc::UnboundedReceiver<ServerEvent>, log_buffer: LogBuffer) -> Self {
        Self {
            rx,
            log_buffer,
            peers: Vec::new(),
            logs: VecDeque::with_capacity(MAX_LOG_LINES),
            log_level: Level::INFO,
            log_scroll: 0,
            auto_scroll: true,
            focused: Panel::Connections,
            should_quit: false,
        }
    }

    pub fn run(mut self, mut terminal: DefaultTerminal) -> std::io::Result<()> {
        while !self.should_quit {
            self.drain_events();
            self.log_buffer.drain_into(&mut self.logs, MAX_LOG_LINES);
            terminal.draw(|frame| self.render(frame))?;
            self.handle_input()?;
        }
        Ok(())
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                ServerEvent::PeerUpdate(peers) => self.peers = peers,
            }
        }
    }

    fn handle_input(&mut self) -> std::io::Result<()> {
        if event::poll(TICK_RATE)? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    if key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL)
                    {
                        self.should_quit = true;
                        return Ok(());
                    }

                    match key.code {
                        // Panel focus
                        KeyCode::Tab => {
                            self.focused = self.focused.next();
                            if self.focused != Panel::Logs {
                                self.auto_scroll = true;
                            }
                        }

                        // Log scrolling (only when Logs panel is focused)
                        KeyCode::Up | KeyCode::Char('k')
                            if self.focused == Panel::Logs =>
                        {
                            self.log_scroll = self.log_scroll.saturating_sub(1);
                            self.auto_scroll = false;
                        }
                        KeyCode::Down | KeyCode::Char('j')
                            if self.focused == Panel::Logs =>
                        {
                            self.log_scroll = self.log_scroll.saturating_add(1);
                        }
                        KeyCode::End if self.focused == Panel::Logs => {
                            self.auto_scroll = true;
                        }

                        // Log level controls (always active)
                        KeyCode::Char('1') => self.log_level = Level::ERROR,
                        KeyCode::Char('2') => self.log_level = Level::WARN,
                        KeyCode::Char('3') => self.log_level = Level::INFO,
                        KeyCode::Char('4') => self.log_level = Level::DEBUG,

                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    fn render(&self, frame: &mut ratatui::Frame) {
        let peer_height = self.peers.len() as u16 + 4;

        let [top, middle, bottom] = Layout::vertical([
            Constraint::Length(peer_height),
            Constraint::Min(8),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        self.render_connections(frame, top);
        self.render_log(frame, middle);
        self.render_status_bar(frame, bottom);
    }

    fn render_connections(&self, frame: &mut ratatui::Frame, area: Rect) {
        let border_color = shared_tui::focused_border_color(self.focused == Panel::Connections);

        let header = Row::new([
            Cell::from("Address"),
            Cell::from("Last Seen"),
            Cell::from("Packets"),
        ])
        .style(Style::default().fg(Color::Cyan).bold())
        .bottom_margin(1);

        let now = Instant::now();
        let rows: Vec<Row> = self
            .peers
            .iter()
            .map(|p| {
                let age = now.duration_since(p.last_seen);
                let age_str = shared_tui::format_elapsed(age);
                let age_color = shared_tui::staleness_color(age, 5, 15);

                Row::new([
                    Cell::from(p.addr.to_string()).style(Style::default().fg(Color::White)),
                    Cell::from(age_str).style(Style::default().fg(age_color)),
                    Cell::from(p.packets_relayed.to_string())
                        .style(Style::default().fg(Color::Magenta)),
                ])
            })
            .collect();

        let title = format!(" Connections ({}) ", self.peers.len());
        let table = Table::new(
            rows,
            [
                Constraint::Percentage(45),
                Constraint::Percentage(25),
                Constraint::Percentage(30),
            ],
        )
        .header(header)
        .block(
            Block::bordered()
                .title(title)
                .title_style(Style::default().fg(Color::Cyan).bold())
                .border_style(Style::default().fg(border_color)),
        );

        frame.render_widget(table, area);
    }

    fn render_log(&self, frame: &mut ratatui::Frame, area: Rect) {
        shared_tui::draw_tracing_log_panel(
            frame,
            area,
            "Log",
            self.focused == Panel::Logs,
            &self.logs,
            self.log_level,
            self.auto_scroll,
            self.log_scroll,
        );
    }

    fn render_status_bar(&self, frame: &mut ratatui::Frame, area: Rect) {
        let mut extra: Vec<ratatui::text::Span> = Vec::new();
        extra.extend(shared_tui::keybind("Tab", "panel"));
        extra.extend(shared_tui::keybind("^|v", "scroll"));
        extra.extend(shared_tui::common_keybinds());

        shared_tui::draw_log_level_bar(frame, area, self.log_level, extra);
    }
}
