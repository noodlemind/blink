use std::io::IsTerminal;

const COMMANDS: &[&str] = &[
    "block",
    "meet",
    "recent",
    "todo",
    "get",
    "open",
    "flush",
    "doctor",
    "reindex",
    "bench",
    "help",
];

#[derive(Debug, PartialEq, Eq)]
pub enum TodoAction {
    List,
    Done(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum RouteAction {
    Help,
    AdvancedHelp,
    Prompt,
    Capture(String),
    Recall(String),
    Block,
    Meet { title: String },
    Recent,
    Todo { action: TodoAction },
    Get { docid: String, context: u32 },
    Open(String),
    Flush,
    Doctor,
    Reindex,
    Bench,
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
            "todo" => {
                if args.len() > 1 && args[1] == "done" {
                    let target = args[2..].join(" ");
                    if target.is_empty() {
                        RouteAction::Help
                    } else {
                        RouteAction::Todo {
                            action: TodoAction::Done(target),
                        }
                    }
                } else {
                    RouteAction::Todo {
                        action: TodoAction::List,
                    }
                }
            }
            "get" => {
                let docid = args.get(1).cloned().unwrap_or_default();
                let context = args
                    .iter()
                    .position(|a| a == "--context")
                    .and_then(|i| args.get(i + 1))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                RouteAction::Get { docid, context }
            }
            "open" => RouteAction::Open(args[1..].join(" ")),
            "flush" => RouteAction::Flush,
            "doctor" => RouteAction::Doctor,
            "reindex" => RouteAction::Reindex,
            "bench" => RouteAction::Bench,
            _ => RouteAction::Help,
        };
    }

    let text = args.join(" ");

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

pub fn recall_with_capture_fallback(
    action: RouteAction,
    interactive: bool,
) -> RouteAction {
    if interactive {
        action
    } else {
        action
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
        let args = vec!["++".into(), "-".into(), "[ ]".into(), "buy".into(), "milk".into()];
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
}
