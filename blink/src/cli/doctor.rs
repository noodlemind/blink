use crate::engine::DoctorReport;

pub fn print_doctor(report: &DoctorReport) {
    println!("blink doctor");
    println!("  home: {}", report.home.display());
    println!("  notebook: {}", report.notebook.display());
    println!(
        "  index: {} ({} entries)",
        report.index_path.display(),
        report.doc_count
    );
    println!("  index queue: {} pending", report.queue_pending);
    println!("  fallback queue: {} pending", report.fallback_pending);
    if report.recovery_pending > 0 {
        println!(
            "  recovery buffers: {} pending (run `/recover` in REPL)",
            report.recovery_pending
        );
    }

    if report.suggest_reindex {
        println!("  suggestion: run `blink reindex`");
    }

    if report.flushed_queue > 0 {
        println!("  flushed {} queued index entries", report.flushed_queue);
    }

    if report.suggest_flush {
        println!("  suggestion: run `blink flush`");
    }

    if report.archived_files > 0 {
        println!("  archived {} daily files", report.archived_files);
    }

    if let Some(ver) = &report.verification {
        println!(
            "  verify: {} (files={}, duplicate_ids={}, pending_wal={}, index_mismatches={})",
            if ver.ok { "ok" } else { "FAILED" },
            ver.checked_files,
            ver.duplicate_ids,
            ver.pending_wal_entries,
            ver.index_mismatches
        );
        for issue in &ver.issues {
            let loc = issue
                .path
                .as_deref()
                .map(|p| format!(" ({p})"))
                .unwrap_or_default();
            println!("    [{}]{} {}", issue.code, loc, issue.message);
        }
    }
}
