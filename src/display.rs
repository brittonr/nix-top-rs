use crate::monitor::BuildInfo;
use ratatui::{
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Row, Table},
    Frame,
};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct ConnectionStatus {
    pub host: String,
    pub status: String,
    pub timestamp: Instant,
}

pub struct App {
    pub builds: Vec<BuildInfo>,
    pub connection_logs: Vec<ConnectionStatus>,
}

impl App {
    pub fn new() -> Self {
        Self {
            builds: Vec::new(),
            connection_logs: Vec::new(),
        }
    }

    pub fn update_builds(&mut self, builds: Vec<BuildInfo>) {
        self.builds = builds;
    }

    pub fn add_connection_log(&mut self, host: String, status: String) {
        self.connection_logs.push(ConnectionStatus {
            host,
            status,
            timestamp: Instant::now(),
        });

        // Keep only last 50 entries
        if self.connection_logs.len() > 50 {
            self.connection_logs.drain(0..1);
        }
    }

    pub fn clear_old_logs(&mut self, max_age_secs: u64) {
        let now = Instant::now();
        self.connection_logs.retain(|log| {
            now.duration_since(log.timestamp).as_secs() < max_age_secs
        });
    }
}

pub fn draw(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(5),      // Summary
            Constraint::Min(10),     // Processes
            Constraint::Length(6),   // Connection logs
            Constraint::Length(1),   // Footer
        ])
        .split(f.area());

    if app.builds.is_empty() {
        let msg = Paragraph::new("No active Nix builds detected")
            .style(Style::default().fg(Color::Yellow))
            .block(Block::default().borders(Borders::ALL).title("Status"));
        f.render_widget(msg, chunks[0]);
    } else {
        // Summary section
        let mut lines = vec![Line::from(Span::styled(
            "Summary per output",
            Style::default().add_modifier(Modifier::BOLD),
        ))];
        lines.push(Line::from(""));

        for build in &app.builds {
            let line = Line::from(vec![
                Span::styled(format!("{:<15}", build.host), Style::default().fg(Color::Magenta)),
                Span::raw(" "),
                Span::styled(format!("{:<10}", build.user), Style::default().fg(Color::Green)),
                Span::raw(format!("{:>4} processes → ", build.process_count)),
                Span::styled(shorten_path(&build.output_path, 70), Style::default().fg(Color::Cyan)),
            ]);
            lines.push(line);
        }

        let summary = Paragraph::new(lines)
            .block(Block::default().borders(Borders::ALL).title("Build Summary"));
        f.render_widget(summary, chunks[0]);

        // Process details
        let mut rows = Vec::new();
        for build in &app.builds {
            for process in &build.processes {
                rows.push(Row::new(vec![
                    truncate(&build.host, 12),
                    build.user.clone(),
                    process.pid.to_string(),
                    process.ppid.to_string(),
                    process.stime.clone(),
                    process.time.clone(),
                    truncate(&process.command, 50),
                ]));
            }
        }

        let header = Row::new(vec!["HOST", "USER", "PID", "PPID", "START", "CPU", "COMMAND"])
            .style(Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD))
            .bottom_margin(1);

        let table = Table::new(
            rows,
            [
                Constraint::Length(12),  // HOST
                Constraint::Length(10),  // USER
                Constraint::Length(8),   // PID
                Constraint::Length(8),   // PPID
                Constraint::Length(8),   // START
                Constraint::Length(8),   // CPU
                Constraint::Min(20),     // COMMAND
            ],
        )
        .header(header)
        .block(Block::default().borders(Borders::ALL).title("Process Details"))
        .column_spacing(1);

        f.render_widget(table, chunks[1]);
    }

    // Connection logs
    render_connection_logs(f, app, chunks[2]);

    // Footer
    let footer = Paragraph::new("Press 'q' to quit | 'r' to refresh")
        .style(Style::default().fg(Color::DarkGray));
    f.render_widget(footer, chunks[3]);
}

fn render_connection_logs(f: &mut Frame, app: &App, area: ratatui::layout::Rect) {
    if app.connection_logs.is_empty() {
        let msg = Paragraph::new("Remote builders: none configured or all connected")
            .style(Style::default().fg(Color::DarkGray))
            .block(Block::default().borders(Borders::ALL).title("Connection Status"));
        f.render_widget(msg, area);
        return;
    }

    // Get the last few connection logs that fit in the area
    let max_lines = area.height.saturating_sub(2) as usize; // Account for borders
    let logs_to_show = app.connection_logs.iter().rev().take(max_lines);

    let mut lines = Vec::new();
    for log in logs_to_show {
        let age = log.timestamp.elapsed().as_secs();
        let color = if log.status.contains("success") || log.status.contains("connected") {
            Color::Green
        } else if log.status.contains("error") || log.status.contains("failed") {
            Color::Red
        } else {
            Color::Yellow
        };

        let line = Line::from(vec![
            Span::styled(format!("[{}s] ", age), Style::default().fg(Color::DarkGray)),
            Span::styled(format!("{:<20}", truncate(&log.host, 20)), Style::default().fg(Color::Cyan)),
            Span::raw(" "),
            Span::styled(&log.status, Style::default().fg(color)),
        ]);
        lines.push(line);
    }

    lines.reverse(); // Show newest at bottom

    let paragraph = Paragraph::new(lines)
        .block(Block::default().borders(Borders::ALL).title("Remote Builder Status"));
    f.render_widget(paragraph, area);
}

fn shorten_path(path: &str, max_len: usize) -> String {
    if path.len() <= max_len {
        return path.to_string();
    }

    // Try to show the end of the path which is usually more informative
    if let Some(last_slash) = path.rfind('/') {
        let end_part = &path[last_slash..];
        if end_part.len() < max_len - 3 {
            return format!("...{}", end_part);
        }
    }

    format!("...{}", &path[path.len().saturating_sub(max_len - 3)..])
}

fn truncate(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        s.to_string()
    } else {
        format!("{}...", &s[..max_len.saturating_sub(3)])
    }
}
