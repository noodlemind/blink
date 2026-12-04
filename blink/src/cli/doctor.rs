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
    println!(
        "  fallback queue: {} pending",
        report.fallback_pending
    );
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
        println!(
            "  flushed {} queued index entries",
            report.flushed_queue
        );
    }

    if report.suggest_flush {
        println!("  suggestion: run `blink flush`");
    }

    if report.archived_files > 0 {
        println!("  archived {} daily files", report.archived_files);
    }
}
