use blink_core::{ReadPort, ReadRequest};

use crate::adapters::checkbox::{convert_trailing_todo, normalize_checkbox_capture};
use crate::adapters::meeting;
use crate::adapters::session;
use crate::engine::Blink;

use super::super::composer::ScopeKind;
use super::get_or_init;

#[derive(Debug, PartialEq, Eq)]
pub enum ReplCommand {
    Noop,
    Quit,
    Help,
    Omnibar(String),
    Capture(String),
    Search(String),
    SearchInteractive,
    Clear,
    EnterScope {
        kind: ScopeKind,
        query: String,
    },
    Links(String),
    OpenUrl(String),
    Get {
        target: String,
        context: u32,
    },
    Recent {
        days: u32,
    },
    Today {
        show_all: bool,
    },
    Day(String),
    Notebooks {
        query: String,
    },
    SwitchNotebook(String),
    OpenNode(String),
    Zoom(Option<String>),
    Unzoom,
    CreateNote(String),
    Promote {
        docid: String,
        title: Option<String>,
    },
    LinkUnlinked(String),
    Backlinks(String),
    Nodes(String),
    EditCurrent,
    EditPage(String),
    EditPrefill(String),
    Edit {
        docid: String,
        body: String,
    },
    Delete {
        docid: String,
    },
    Defer {
        target: String,
        date_expr: String,
    },
    TemplateList,
    TemplateNew(String),
    TemplateUse(String),
    Alias(String),
    Back,
    Forward,
    Undo,
    Redo,
    TodoList,
    TodoAdd(String),
    TodoDonePicker,
    TodoDone(String),
    Meet(Option<String>),
    MeetEnd,
    MeetCancel,
    MeetPrep,
    Reindex,
    Recover,
    HomeShow,
    HomeSet(String),
    HomeReset,
    Web,
    Ext {
        name: String,
        args: Vec<String>,
    },
    Usage(String),
    Unknown(String),
}

impl ReplCommand {
    pub fn parse(line: &str) -> Self {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Self::Noop;
        }

        // `//...` escapes a literal leading slash.
        if let Some(escaped) = trimmed.strip_prefix("//") {
            let text = format!("/{escaped}");
            if text.trim().is_empty() {
                return Self::Noop;
            }
            return Self::Capture(text);
        }

        // `++ <text>` forces capture (stripping `++` cleanly).
        if let Some(rest) = trimmed.strip_prefix("++") {
            let text = rest.trim();
            if text.is_empty() {
                return Self::Noop;
            }
            return Self::Capture(text.to_string());
        }

        if !trimmed.starts_with('/') {
            if let Some(converted) = convert_trailing_todo(trimmed) {
                return Self::Capture(converted);
            }
            if let Some(meet_args) = meeting::strip_trailing_meet(trimmed) {
                return Self::Meet(Some(meet_args));
            }
        }

        if trimmed.contains('\n') {
            return Self::Capture(trimmed.to_string());
        }

        if !trimmed.starts_with('/') {
            if normalize_checkbox_capture(trimmed).is_some() {
                return Self::Capture(trimmed.to_string());
            }
            return Self::Omnibar(trimmed.to_string());
        }

        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();

        match cmd {
            "/quit" | "/q" | "/exit" => Self::Quit,
            "/help" | "/?" => Self::Help,
            "/today" => {
                if rest.is_empty() {
                    Self::Today { show_all: false }
                } else if matches!(rest.to_ascii_lowercase().as_str(), "all" | "--all" | "full") {
                    Self::Today { show_all: true }
                } else {
                    Self::Usage("usage: /today [all]".into())
                }
            }
            "/day" | "/d" => {
                if rest.is_empty() {
                    Self::Today { show_all: false }
                } else {
                    Self::Day(rest.to_string())
                }
            }
            "/notebooks" | "/settings" | "/dashboard" => Self::Notebooks {
                query: rest.to_string(),
            },
            "/nb" | "/notebook" => {
                if rest.is_empty() {
                    Self::Notebooks {
                        query: String::new(),
                    }
                } else {
                    Self::SwitchNotebook(rest.to_string())
                }
            }
            "/links" | "/urls" => Self::Links(rest.to_string()),
            "/tasks" | "/task" => Self::EnterScope {
                kind: ScopeKind::Tasks,
                query: rest.to_string(),
            },
            "/notes" | "/pages" => Self::EnterScope {
                kind: ScopeKind::Notes,
                query: rest.to_string(),
            },
            "/go" => {
                if rest.is_empty() {
                    Self::Usage("usage: /go <n>".into())
                } else {
                    Self::OpenUrl(rest.to_string())
                }
            }
            "/open" | "/o" | "/node" => {
                if rest.is_empty() {
                    Self::Usage(format!("usage: {cmd} <page>"))
                } else {
                    Self::OpenNode(rest.to_string())
                }
            }
            "/page" | "/p" => {
                if rest.is_empty() {
                    Self::Nodes(String::new())
                } else {
                    Self::OpenNode(rest.to_string())
                }
            }
            "/zoom" | "/z" => {
                if rest.is_empty() {
                    Self::Zoom(None)
                } else {
                    Self::Zoom(Some(rest.to_string()))
                }
            }
            "/unzoom" => Self::Unzoom,
            "/clear" | "/cls" => Self::Clear,
            "/note" | "/new" => {
                if rest.is_empty() {
                    Self::Usage(format!("usage: {cmd} <title>"))
                } else {
                    Self::CreateNote(rest.to_string())
                }
            }
            "/promote" => {
                let mut ep = rest.splitn(2, char::is_whitespace);
                let docid = ep.next().unwrap_or("").trim();
                let title = ep.next().map(str::trim).filter(|s| !s.is_empty());
                if docid.is_empty() {
                    Self::Usage("usage: /promote <#id|n> [title]".into())
                } else {
                    Self::Promote {
                        docid: docid.to_string(),
                        title: title.map(str::to_string),
                    }
                }
            }
            "/connect" | "/link" => {
                if rest.is_empty() {
                    Self::Usage("usage: /connect [n|#id] <page|#tag|u1>".into())
                } else {
                    Self::LinkUnlinked(rest.to_string())
                }
            }
            "/tag" => {
                let Some(token) = session::format_tag_token(rest) else {
                    return Self::Usage("usage: /tag <name>".into());
                };
                Self::LinkUnlinked(token)
            }
            "/backlinks" | "/bl" => {
                if rest.is_empty() {
                    Self::Usage("usage: /backlinks <node>".into())
                } else {
                    Self::Backlinks(rest.to_string())
                }
            }
            "/nodes" => Self::Nodes(rest.to_string()),
            "/undo" => Self::Undo,
            "/redo" => Self::Redo,
            "/back" => Self::Back,
            "/forward" => Self::Forward,
            "/alias" => {
                if rest.is_empty() {
                    Self::Usage("usage: /alias <name> (or /alias <page> = <name>)".into())
                } else {
                    Self::Alias(rest.to_string())
                }
            }
            "/defer" | "/reschedule" => {
                let mut ep = rest.splitn(2, char::is_whitespace);
                let target = ep.next().unwrap_or("").trim();
                let date_expr = ep.next().unwrap_or("").trim();
                if target.is_empty() || date_expr.is_empty() {
                    Self::Usage("usage: /defer <#ref|n|text> <date>".into())
                } else {
                    Self::Defer {
                        target: target.to_string(),
                        date_expr: date_expr.to_string(),
                    }
                }
            }
            "/template" | "/templates" | "/tpl" => {
                if rest.is_empty() {
                    Self::TemplateList
                } else if let Some(after_new) = rest.strip_prefix("new") {
                    if after_new.is_empty() {
                        Self::Usage("usage: /template new <name>".into())
                    } else if after_new.starts_with(char::is_whitespace) {
                        let name = after_new.trim();
                        if name.is_empty() {
                            Self::Usage("usage: /template new <name>".into())
                        } else {
                            Self::TemplateNew(name.to_string())
                        }
                    } else {
                        Self::TemplateUse(rest.to_string())
                    }
                } else {
                    Self::TemplateUse(rest.to_string())
                }
            }
            "/capture" | "/c" => {
                if rest.is_empty() {
                    Self::Usage(format!("usage: {cmd} <text>"))
                } else {
                    Self::Capture(rest.to_string())
                }
            }
            "/search" | "/find" | "/s" => {
                if rest.is_empty() {
                    Self::SearchInteractive
                } else {
                    Self::Search(rest.to_string())
                }
            }
            "/get" => parse_get(rest),
            "/recent" => {
                let days = if rest.is_empty() {
                    7
                } else {
                    match rest.parse::<u32>() {
                        Ok(d) => d,
                        Err(_) => {
                            return Self::Usage(format!("usage: /recent [days] (invalid: {rest})"))
                        }
                    }
                };
                Self::Recent { days }
            }
            "/edit" => {
                if rest.is_empty() {
                    Self::EditCurrent
                } else {
                    let mut ep = rest.splitn(2, char::is_whitespace);
                    let first = ep.next().unwrap_or("").trim();
                    let tail = ep.next().unwrap_or("").trim();
                    if is_edit_docid_token(first, &[]) {
                        if tail.is_empty() {
                            Self::EditPrefill(first.to_string())
                        } else {
                            Self::Edit {
                                docid: first.to_string(),
                                body: tail.to_string(),
                            }
                        }
                    } else {
                        Self::EditPage(rest.to_string())
                    }
                }
            }
            "/delete" | "/rm" => {
                if rest.is_empty() {
                    Self::Usage(format!("usage: {cmd} <#id|n>"))
                } else {
                    Self::Delete {
                        docid: rest.to_string(),
                    }
                }
            }
            "/todo" | "/todos" => {
                if rest.is_empty() {
                    Self::TodoList
                } else if rest == "done" {
                    Self::Usage("usage: /todo done <text|#ref>".into())
                } else if let Some(target) = rest
                    .strip_prefix("done")
                    .filter(|s| s.starts_with(char::is_whitespace))
                {
                    let t = target.trim();
                    if t.is_empty() {
                        Self::Usage("usage: /todo done <text|#ref>".into())
                    } else {
                        Self::TodoDone(t.to_string())
                    }
                } else {
                    Self::TodoAdd(rest.to_string())
                }
            }
            "/done" => {
                if rest.is_empty() {
                    Self::TodoDonePicker
                } else {
                    Self::TodoDone(rest.to_string())
                }
            }
            "/meet" => {
                if rest.is_empty() {
                    Self::Meet(None)
                } else {
                    Self::Meet(Some(rest.to_string()))
                }
            }
            "/end" => Self::MeetEnd,
            "/cancel" => Self::MeetCancel,
            "/prep" => Self::MeetPrep,
            "/web" | "/serve" => Self::Web,
            "/reindex" => Self::Reindex,
            "/recover" => Self::Recover,
            "/home" => {
                if rest.is_empty() {
                    Self::HomeShow
                } else if matches!(rest, "reset" | "--reset") {
                    Self::HomeReset
                } else {
                    Self::HomeSet(rest.to_string())
                }
            }
            "/ext" => {
                let mut ep = rest.split_whitespace();
                let Some(name) = ep.next() else {
                    return Self::Usage("usage: /ext <name> [args...]".into());
                };
                Self::Ext {
                    name: name.to_string(),
                    args: ep.map(str::to_string).collect(),
                }
            }
            other => Self::Unknown(other.to_string()),
        }
    }
}

pub(super) fn is_edit_docid_token(tok: &str, known_docids: &[String]) -> bool {
    if tok.parse::<usize>().is_ok_and(|n| n >= 1) {
        return true;
    }
    if let Some(hex) = tok.strip_prefix('#') {
        return (4..=16).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    if (4..=16).contains(&tok.len()) && tok.chars().all(|c| c.is_ascii_hexdigit()) {
        let tok_lower = tok.to_ascii_lowercase();
        return known_docids
            .iter()
            .any(|id| id.to_ascii_lowercase().starts_with(&tok_lower));
    }
    false
}

pub(super) fn refine_edit_command(cmd: ReplCommand, known_docids: &[String]) -> ReplCommand {
    let ReplCommand::EditPage(rest) = cmd else {
        return cmd;
    };
    let mut parts = rest.splitn(2, char::is_whitespace);
    let first = parts.next().unwrap_or("").trim();
    let tail = parts.next().unwrap_or("").trim();
    if is_edit_docid_token(first, &[]) || !is_edit_docid_token(first, known_docids) {
        return ReplCommand::EditPage(rest);
    }
    if tail.is_empty() {
        ReplCommand::EditPrefill(first.to_string())
    } else {
        ReplCommand::Edit {
            docid: first.to_string(),
            body: tail.to_string(),
        }
    }
}

pub(super) fn resolve_edit_page_if_hex_id<F: FnOnce() -> Blink>(
    cmd: ReplCommand,
    engine: &mut Option<Blink>,
    init_opt: &mut Option<F>,
) -> ReplCommand {
    let ReplCommand::EditPage(ref rest) = cmd else {
        return cmd;
    };
    let mut parts = rest.splitn(2, char::is_whitespace);
    let first = parts.next().unwrap_or("").trim();
    let tail = parts.next().unwrap_or("").trim();
    if !(4..=16).contains(&first.len()) || !first.chars().all(|c| c.is_ascii_hexdigit()) {
        return cmd;
    }
    let eng = get_or_init(engine, init_opt);
    if tail.is_empty() && eng.resolve_node(rest).ok().flatten().is_some() {
        return cmd;
    }
    if eng.substrate().read(&ReadRequest::docid(first, 0)).is_ok()
        || eng.find_checkbox_by_ref(first).ok().flatten().is_some()
    {
        if tail.is_empty() {
            ReplCommand::EditPrefill(first.to_string())
        } else {
            ReplCommand::Edit {
                docid: first.to_string(),
                body: tail.to_string(),
            }
        }
    } else {
        cmd
    }
}

pub(super) fn parse_get(rest: &str) -> ReplCommand {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    let Some(target) = tokens.first() else {
        return ReplCommand::Usage("usage: /get <#docid|index> [--context N]".into());
    };
    let mut context = 0u32;
    let mut i = 1;
    while i < tokens.len() {
        if tokens[i] == "--context" {
            if let Some(val) = tokens.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
                context = val;
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    ReplCommand::Get {
        target: (*target).to_string(),
        context,
    }
}

pub(super) fn skips_scope_refresh(cmd: &ReplCommand) -> bool {
    matches!(
        cmd,
        ReplCommand::Help
            | ReplCommand::Recent { .. }
            | ReplCommand::Get { .. }
            | ReplCommand::HomeShow
            | ReplCommand::Nodes(_)
            | ReplCommand::Backlinks(_)
            | ReplCommand::Links(_)
            | ReplCommand::Unknown(_)
            | ReplCommand::Usage(_)
            | ReplCommand::Clear
            | ReplCommand::Web
    )
}

pub(super) fn command_mutates_vault(cmd: &ReplCommand) -> bool {
    matches!(
        cmd,
        ReplCommand::Omnibar(_)
            | ReplCommand::Capture(_)
            | ReplCommand::CreateNote(_)
            | ReplCommand::Promote { .. }
            | ReplCommand::LinkUnlinked(_)
            | ReplCommand::Edit { .. }
            | ReplCommand::Delete { .. }
            | ReplCommand::Defer { .. }
            | ReplCommand::Alias(_)
            | ReplCommand::Undo
            | ReplCommand::Redo
            | ReplCommand::TodoAdd(_)
            | ReplCommand::TodoDone(_)
            | ReplCommand::Meet(_)
            | ReplCommand::MeetCancel
            | ReplCommand::MeetPrep
            | ReplCommand::Reindex
            | ReplCommand::Recover
            | ReplCommand::HomeSet(_)
            | ReplCommand::HomeReset
            | ReplCommand::SwitchNotebook(_)
            | ReplCommand::TemplateNew(_)
            | ReplCommand::TemplateUse(_)
    )
}
