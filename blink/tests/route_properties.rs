#![allow(clippy::unwrap_used)]

use blink::cli::app::parse_args;
use blink::cli::route::{resolve_route, RouteAction};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        (self.next_u64() as usize) % upper
    }

    fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.gen_range(items.len())]
    }
}

#[test]
fn prop_cli_parse_and_route_are_panic_free_and_respect_core_invariants() {
    let mut rng = Rng::new(0xC11_2026_1210_9999);
    let vocab = [
        "+",
        "++",
        "?",
        "+idea",
        "?idea",
        "--",
        "--json",
        "--verify",
        "--batch",
        "--days",
        "30",
        "notanumber",
        "--where",
        "status=active",
        "badfilter",
        "--notebook",
        "project/ae",
        "--home",
        "/tmp/blink-fuzz",
        "--unknown-flag",
        "doc",
        "get",
        "search",
        "todo",
        "doctor",
        "web",
        "serve",
        "--no-open",
        "--port",
        "4173",
        "notes/a.md",
        "spaced note text",
        "bareword",
    ];

    for case_idx in 0..1000 {
        let argc = rng.gen_range(8);
        let argv: Vec<String> = (0..argc)
            .map(|_| (*rng.choose(&vocab)).to_string())
            .collect();
        let stdin_tty = rng.gen_range(2) == 0;

        let (filtered, opts) = parse_args(argv.clone());
        let action = resolve_route(&filtered, stdin_tty);

        // Invariant 1: `--` stops option parsing; every token after `--` reaches `filtered`.
        if let Some(pos) = argv.iter().position(|t| t == "--") {
            let tail = &argv[pos + 1..];
            assert!(
                filtered.ends_with(tail),
                "case {case_idx}: `--` dropped trailing args: argv={argv:?}, filtered={filtered:?}"
            );
        }

        // Invariant 2: if filtered starts with `++` and has words after it, route MUST be Capture.
        if filtered.first().map(String::as_str) == Some("++") && filtered.len() > 1 {
            assert!(
                matches!(action, RouteAction::Capture(_)),
                "case {case_idx}: `++` routed to {action:?} instead of Capture"
            );
        }

        // Invariant 3: `+idea` as single non-spaced token must NEVER trigger Capture.
        if filtered.len() == 1 && filtered[0] == "+idea" {
            assert!(
                matches!(action, RouteAction::Recall(ref q) if q == "+idea"),
                "case {case_idx}: `+idea` captured instead of recalled: {action:?}"
            );
        }

        let _ = opts.verify;
    }
}

#[test]
fn ext_forwards_flags_verbatim_and_get_context_reset_parse_cleanly() {
    let (filtered, opts) = parse_args(vec![
        "--notebook".into(),
        "work".into(),
        "ext".into(),
        "stats".into(),
        "--json".into(),
        "--days".into(),
        "abc".into(),
        "--unknown".into(),
    ]);
    assert_eq!(opts.notebook.as_deref(), Some("work"));
    assert!(!opts.json);
    assert!(opts.unknown_flags.is_empty());
    assert!(opts.invalid_flags.is_empty());
    assert_eq!(
        resolve_route(&filtered, true),
        RouteAction::Ext {
            name: "stats".into(),
            args: vec![
                "--json".into(),
                "--days".into(),
                "abc".into(),
                "--unknown".into()
            ],
        }
    );

    let (get_filtered, get_opts) = parse_args(vec![
        "get".into(),
        "--context".into(),
        "2".into(),
        "#abc123".into(),
        "--json".into(),
    ]);
    assert_eq!(get_opts.context, Some(2));
    assert!(get_opts.json);
    assert_eq!(
        resolve_route(&get_filtered, true),
        RouteAction::Get {
            docid: "#abc123".into(),
            context: 0,
        }
    );

    let (home_filtered, home_opts) =
        parse_args(vec!["home".into(), "--reset".into(), "--json".into()]);
    assert!(home_opts.reset);
    assert!(home_opts.json);
    assert!(home_opts.unknown_flags.is_empty());
    assert_eq!(home_filtered, vec!["home".to_string()]);
}
