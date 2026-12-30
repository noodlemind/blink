use serde::Serialize;

use crate::engine::{CheckboxItem, DoctorReport, NoteRef, SearchResult};

pub fn print_capture(quiet: bool, json: bool, note: Option<&NoteRef>) {
    if json {
        if let Some(note) = note {
            println!("{}", serde_json::to_string_pretty(note).unwrap_or_default());
        } else {
            println!(r#"{{"status":"saved"}}"#);
        }
        return;
    }
    if !quiet {
        println!("\u{2713} saved");
    }
}

pub fn print_matches(results: &[SearchResult], json: bool, verbose: bool) {
    if results.is_empty() {
        if !json {
            println!("no matches");
        } else {
            println!("[]");
        }
        return;
    }

    if json {
        #[derive(Serialize)]
        struct Row<'a> {
            display: &'a str,
            docid: &'a str,
            path: &'a str,
            line_start: u32,
            score: f64,
        }
        let rows: Vec<Row> = results
            .iter()
            .map(|r| Row {
                display: &r.display,
                docid: &r.docid,
                path: &r.path,
                line_start: r.line_start,
                score: r.score,
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&rows).unwrap_or_default()
        );
        return;
    }

    for r in results {
        if verbose {
            println!("#{} {}:{} {}", r.docid, r.path, r.line_start, r.display);
        } else {
            println!("{}", r.display);
        }
    }
}

fn checkboxes_to_json(items: &[CheckboxItem]) -> String {
    #[derive(Serialize)]
    struct Row<'a> {
        text: &'a str,
        r#ref: &'a str,
    }
    let rows: Vec<Row> = items
        .iter()
        .map(|item| Row {
            text: &item.text,
            r#ref: &item.ref_id,
        })
        .collect();
    serde_json::to_string_pretty(&rows).unwrap_or_default()
}

pub fn print_checkboxes(items: &[CheckboxItem], json: bool, verbose: bool) {
    if items.is_empty() {
        if json {
            println!("[]");
        } else {
            println!("no open items");
        }
        return;
    }

    if json {
        println!("{}", checkboxes_to_json(items));
        return;
    }

    for item in items {
        if verbose {
            println!("#{} {}", item.ref_id, item.text);
        } else {
            println!("{}", item.text);
        }
    }
}

pub fn print_ambiguous_checkboxes(items: &[CheckboxItem]) {
    for item in items {
        println!("#{} {}", item.ref_id, item.text);
    }
}

pub fn print_doctor(report: &DoctorReport, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(report).unwrap_or_default()
        );
        return;
    }
    super::doctor::print_doctor(report);
}

pub fn print_count_action(action: &str, count: u32, json: bool) {
    if json {
        #[derive(Serialize)]
        struct Row<'a> {
            action: &'a str,
            count: u32,
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&Row { action, count }).unwrap_or_default()
        );
        return;
    }
    println!("\u{2713} {action} {count} entries");
}

pub fn print_version() {
    println!("blink {}", env!("CARGO_PKG_VERSION"));
}

pub fn print_help() {
    println!(
        "blink — capture and recall from the terminal\n\n  \
         blink \"<words>\"        save a thought (quoted)\n  \
         blink ++ <words>       save a thought\n  \
         blink search <words>   find notes with all these words\n  \
         blink <words>          same as search (unquoted)\n  \
         blink todo <words>     add a task\n  \
         blink todo             list open tasks\n  \
         blink todo done <text>  complete a task\n  \
         blink                  open your notebook full screen (--inline to stay in the shell)\n  \
         blink web              open local browser UI\n  \
         blink block            write more than one line\n  \
         blink meet             capture a session\n\n\
         In zsh, words like ? and * need quotes. To type them freely, add this to ~/.zshrc:\n  \
         alias blink='noglob blink'\n\n\
         Notes default to ~/blink (override with `blink home <path>` or BLINK_HOME)."
    );
}

pub fn print_advanced_help() {
    println!(
        "advanced commands:\n  \
         blink recent        entries from the last 7 days\n  \
         blink todo [list]       open checkbox items\n  \
         blink todo add <text>   add a task (task/tasks are aliases)\n  \
         blink todo done <text|#ref> cross out an item\n  \
         blink get #id           fetch entry by docid\n  \
         blink open <query>      open top match in $VISUAL or $EDITOR\n  \
         blink note <title>      create permanent zettel note\n  \
         blink nodes [query]     list zettels & linked nodes\n  \
         blink backlinks <title> show linked & unlinked references\n  \
         blink promote #id       distill daily block into zettel\n  \
         blink flush             drain fallback queue\n  \
         blink doctor [--verify] diagnostics & invariant verification\n  \
         blink reindex           rebuild search index\n  \
         blink home [path]       show or set notes directory (--reset clears)\n  \
         blink web [--port N] [--no-open]  start local web companion UI (alias: serve)\n  \
         blink ext <name>        run external blink-<name> binary\n  \
         blink doc <op>          structured document & lifecycle commands (put/get/amend/supersede/retire/list/search/links/graph/path/trail/notebooks/batch)\n  \
         blink bench             performance benchmarks\n\n\
         flags: --home <path> --notebook <name|path> --port <N> --no-open --inline --version --json --batch --verify --where <k=v> --prefix <p> --limit <N> --depth <N> --direction <in|out|both> --kind <k> --format <fmt> --orphans --dangling --cycles --backlinks --context <N> --expect-rev <rev> --stdin --no-update-old --to <path> --op-id <id> --op <op> --actor <name> --reason <text> --set <k=v> --add <k=v> --remove <k=v> --unset <k> --reset --explain --open --no-index --days <N> -v/--verbose -q/--quiet"
    );
}
