use std::io::IsTerminal;

const COMMANDS: &[&str] = &[
    "block",
    "meet",
    "recent",
    "todo",
    "todos",
    "task",
    "tasks",
    "search",
    "find",
    "version",
    "get",
    "open",
    "note",
    "nodes",
    "backlinks",
    "promote",
    "flush",
    "doctor",
    "reindex",
    "bench",
    "home",
    "doc",
    "ext",
    "web",
    "serve",
    "help",
];

#[derive(Debug, PartialEq, Eq)]
pub enum TodoAction {
    List,
    Add(String),
    Done(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum HomeAction {
    Show,
    Set(String),
    Reset,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RouteAction {
    Help,
    AdvancedHelp,
    Version,
    Home(HomeAction),
    Prompt,
    Web,
    Capture(String),
    Recall(String),
    Block,
    Meet {
        title: String,
    },
    Recent,
    Todo {
        action: TodoAction,
    },
    Get {
        docid: String,
        context: u32,
    },
    Open(String),
    Note {
        title: String,
    },
    Nodes {
        query: String,
    },
    Backlinks(String),
    Promote {
        docid: String,
        title: Option<String>,
    },
    Flush,
    Doctor,
    Reindex,
    Bench,
    Ext {
        name: String,
        args: Vec<String>,
    },
    Doc(Vec<String>),
    PipeBlock,
}

pub fn resolve_route(args: &[String], stdin_tty: bool) -> RouteAction {
    if args.is_empty() {
        if stdin_tty && std::io::stdout().is_terminal() {
            return RouteAction::Prompt;
        }
        if !stdin_tty {
            return RouteAction::PipeBlock;
        }
        return RouteAction::Help;
    }

    let first = args[0].as_str();

    if matches!(first, "--help" | "-h" | "help") {
        if args.get(1).is_some_and(|a| a == "advanced") {
            return RouteAction::AdvancedHelp;
        }
        return RouteAction::Help;
    }

    if matches!(first, "--version" | "-V" | "version") {
        return RouteAction::Version;
    }

    if COMMANDS.contains(&first) {
        return match first {
            "block" => RouteAction::Block,
            "meet" => {
                let title = if args.len() > 2 && args[1] == "start" {
                    args[2..].join(" ")
                } else if args.len() > 1 {
                    args[1..].join(" ")
                } else {
                    "Session".into()
                };
                RouteAction::Meet { title }
            }
            "recent" => RouteAction::Recent,
            "todo" | "todos" | "task" | "tasks" => resolve_todo(&args[1..]),
            "search" | "find" => {
                let query = args[1..].join(" ");
                if query.is_empty() {
                    RouteAction::Help
                } else {
                    RouteAction::Recall(query)
                }
            }
            "version" => RouteAction::Version,
            "get" => {
                let mut docid = String::new();
                let mut context = 0u32;
                let mut i = 1usize;
                while i < args.len() {
                    if args[i] == "--context" {
                        if let Some(n) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                            context = n;
                            i += 2;
                            continue;
                        }
                    } else if docid.is_empty() {
                        docid = args[i].clone();
                    }
                    i += 1;
                }
                RouteAction::Get { docid, context }
            }
            "open" => RouteAction::Open(args[1..].join(" ")),
            "note" => {
                let title = args[1..].join(" ");
                if title.trim().is_empty() {
                    RouteAction::Help
                } else {
                    RouteAction::Note { title }
                }
            }
            "nodes" => RouteAction::Nodes {
                query: args[1..].join(" "),
            },
            "backlinks" => {
                let title = args[1..].join(" ");
                if title.trim().is_empty() {
                    RouteAction::Help
                } else {
                    RouteAction::Backlinks(title)
                }
            }
            "promote" => {
                let Some(docid) = args.get(1).cloned() else {
                    return RouteAction::Help;
                };
                let title = if args.len() > 2 {
                    Some(args[2..].join(" "))
                } else {
                    None
                };
                RouteAction::Promote { docid, title }
            }
            "flush" => RouteAction::Flush,
            "doctor" => RouteAction::Doctor,
            "reindex" => RouteAction::Reindex,
            "bench" => RouteAction::Bench,
            "home" => {
                if args.len() <= 1 {
                    RouteAction::Home(HomeAction::Show)
                } else if args.len() == 2 && matches!(args[1].as_str(), "--reset" | "reset") {
                    RouteAction::Home(HomeAction::Reset)
                } else {
                    let target = args[1..].join(" ").trim().to_string();
                    if target.is_empty() {
                        RouteAction::Home(HomeAction::Show)
                    } else {
                        RouteAction::Home(HomeAction::Set(target))
                    }
                }
            }
            "ext" => {
                let Some(name) = args.get(1).cloned() else {
                    return RouteAction::AdvancedHelp;
                };
                RouteAction::Ext {
                    name,
                    args: args[2..].to_vec(),
                }
            }
            "doc" => RouteAction::Doc(args[1..].to_vec()),
            "web" | "serve" => RouteAction::Web,
            _ => RouteAction::Help,
        };
    }

    let text = args.join(" ");

    // `+` / `?` are prefixes only as their own argv token (or `++` / `"? "`).
    // `blink +idea` stays a search so a literal leading plus is not captured.
    if args[0] == "+" {
        let captured = args[1..].join(" ");
        let captured = captured.trim();
        if !captured.is_empty() {
            return RouteAction::Capture(captured.to_string());
        }
    }

    if args[0] == "?" || text.starts_with("? ") {
        let query = if args[0] == "?" {
            args[1..].join(" ")
        } else {
            text[1..].to_string()
        };
        let query = query.trim();
        if query.is_empty() {
            return RouteAction::Help;
        }
        return RouteAction::Recall(query.to_string());
    }

    if let Some(capture) = text.strip_prefix("++") {
        let t = capture.trim();
        if !t.is_empty() {
            return RouteAction::Capture(t.to_string());
        }
    }

    if !stdin_tty && args.len() > 1 {
        // piped stdin with extra args is ambiguous unless ++ capture (handled above)
        return RouteAction::Help;
    }

    if args.len() == 1 && (text.starts_with('"') || text.contains(' ')) {
        // multi-word or quoted → capture (hotkey friendly)
        let unquoted = text.trim_matches('"');
        if !unquoted.is_empty() {
            return RouteAction::Capture(unquoted.to_string());
        }
    }

    // bare words default to recall
    RouteAction::Recall(text)
}

fn resolve_todo(args: &[String]) -> RouteAction {
    let Some(first) = args.first() else {
        return RouteAction::Todo {
            action: TodoAction::List,
        };
    };

    match first.as_str() {
        "list" | "ls" => RouteAction::Todo {
            action: TodoAction::List,
        },
        "add" | "new" | "create" => todo_text_action(&args[1..], TodoAction::Add),
        "done" | "complete" | "check" => todo_text_action(&args[1..], TodoAction::Done),
        _ => todo_text_action(args, TodoAction::Add),
    }
}

fn todo_text_action<F>(args: &[String], action: F) -> RouteAction
where
    F: FnOnce(String) -> TodoAction,
{
    let text = args.join(" ");
    if text.trim().is_empty() {
        RouteAction::Help
    } else {
        RouteAction::Todo {
            action: action(text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_capture_plus_plus() {
        let args = vec!["++".into(), "buy".into(), "milk".into()];
        assert_eq!(
            resolve_route(&args, true),
            RouteAction::Capture("buy milk".into())
        );
    }

    #[test]
    fn routes_recall_bare() {
        let args = vec!["kubernetes".into()];
        assert_eq!(
            resolve_route(&args, true),
            RouteAction::Recall("kubernetes".into())
        );
    }

    #[test]
    fn routes_capture_plus_plus_non_tty() {
        let args = vec!["++".into(), "hello".into(), "rust".into()];
        assert_eq!(
            resolve_route(&args, false),
            RouteAction::Capture("hello rust".into())
        );
    }

    #[test]
    fn routes_checkbox_capture_plus_plus() {
        let args = vec![
            "++".into(),
            "-".into(),
            "[ ]".into(),
            "buy".into(),
            "milk".into(),
        ];
        assert_eq!(
            resolve_route(&args, true),
            RouteAction::Capture("- [ ] buy milk".into())
        );
    }

    #[test]
    fn routes_todo_done() {
        let args = vec!["todo".into(), "done".into(), "buy".into(), "milk".into()];
        assert_eq!(
            resolve_route(&args, true),
            RouteAction::Todo {
                action: TodoAction::Done("buy milk".into())
            }
        );
    }

    #[test]
    fn routes_version_flags() {
        assert_eq!(
            resolve_route(&["--version".into()], true),
            RouteAction::Version
        );
        assert_eq!(resolve_route(&["-V".into()], true), RouteAction::Version);
    }

    #[test]
    fn routes_explicit_search() {
        let args = vec!["search".into(), "buy".into(), "milk".into()];
        assert_eq!(
            resolve_route(&args, true),
            RouteAction::Recall("buy milk".into())
        );
    }

    #[test]
    fn routes_todo_add_and_task_alias() {
        let args = vec!["task".into(), "add".into(), "buy".into(), "milk".into()];
        assert_eq!(
            resolve_route(&args, true),
            RouteAction::Todo {
                action: TodoAction::Add("buy milk".into())
            }
        );

        let shorthand = vec!["todo".into(), "review".into(), "PR".into()];
        assert_eq!(
            resolve_route(&shorthand, true),
            RouteAction::Todo {
                action: TodoAction::Add("review PR".into())
            }
        );
    }

    #[test]
    fn routes_todo_list_aliases() {
        for command in ["todo", "todos", "task", "tasks"] {
            assert_eq!(
                resolve_route(&[command.into()], true),
                RouteAction::Todo {
                    action: TodoAction::List
                }
            );
        }
    }

    #[test]
    fn routes_ext_command() {
        let args = vec!["ext".into(), "stats".into(), "--json".into()];
        assert_eq!(
            resolve_route(&args, true),
            RouteAction::Ext {
                name: "stats".into(),
                args: vec!["--json".into()],
            }
        );
    }

    #[test]
    fn routes_capture_single_plus() {
        assert_eq!(
            resolve_route(&["+".into(), "idea".into()], true),
            RouteAction::Capture("idea".into())
        );
        assert_eq!(
            resolve_route(&["+".into(), "buy".into(), "milk".into()], true),
            RouteAction::Capture("buy milk".into())
        );
        assert_eq!(
            resolve_route(&["+".into(), "idea".into()], false),
            RouteAction::Capture("idea".into())
        );
    }

    #[test]
    fn routes_search_question_shorthand() {
        assert_eq!(
            resolve_route(&["?".into(), "kubernetes".into()], true),
            RouteAction::Recall("kubernetes".into())
        );
        assert_eq!(
            resolve_route(&["?".into(), "buy".into(), "milk".into()], false),
            RouteAction::Recall("buy milk".into())
        );
        assert_eq!(
            resolve_route(&["? ship plan".into()], true),
            RouteAction::Recall("ship plan".into())
        );
        assert_eq!(resolve_route(&["?".into()], true), RouteAction::Help);
    }

    #[test]
    fn plus_or_question_inside_a_word_is_not_a_prefix() {
        assert_eq!(
            resolve_route(&["+idea".into()], true),
            RouteAction::Recall("+idea".into())
        );
        assert_eq!(
            resolve_route(&["?kubernetes".into()], true),
            RouteAction::Recall("?kubernetes".into())
        );
    }

    #[test]
    fn routes_home_commands() {
        assert_eq!(
            resolve_route(&["home".into()], true),
            RouteAction::Home(HomeAction::Show)
        );
        assert_eq!(
            resolve_route(&["home".into(), "--reset".into()], true),
            RouteAction::Home(HomeAction::Reset)
        );
        assert_eq!(
            resolve_route(&["home".into(), "reset".into()], true),
            RouteAction::Home(HomeAction::Reset)
        );
        assert_eq!(
            resolve_route(&["home".into(), "/tmp/my-blink".into()], true),
            RouteAction::Home(HomeAction::Set("/tmp/my-blink".into()))
        );
    }

    #[test]
    fn routes_web_and_serve() {
        assert_eq!(resolve_route(&["web".into()], true), RouteAction::Web);
        assert_eq!(resolve_route(&["serve".into()], false), RouteAction::Web);
    }
}
