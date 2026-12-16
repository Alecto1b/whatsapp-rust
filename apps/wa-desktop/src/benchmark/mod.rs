//! Benchmark contract for the reference-compatible desktop tour.
//! The source SHA pins the workload, rather than the upstream README.
mod plan;
pub use plan::Plan;
pub(crate) use plan::{EXPECTED_CHECKS, MINIMIZED_CHECK, SEARCH_CHECK, SETTLE_CHECK, SWEEP_CHECKS};

#[cfg(target_os = "linux")]
pub mod probe;

pub mod fixture;

#[cfg(test)]
mod scroll_model;

#[cfg(target_os = "linux")]
pub mod report;

#[cfg(target_os = "linux")]
pub mod runner;

/// A one-shot observation from Iced's redraw subscription, not proof of GPU
/// presentation or of the complete benchmark workload.
pub fn write_start_mark(mut out: impl std::io::Write, window: [f32; 2]) -> std::io::Result<()> {
    let mut marker = serde_json::to_vec(&serde_json::json!({
        "event": "start",
        "window": window,
        "source": "iced_redraw",
    }))
    .map_err(std::io::Error::other)?;
    marker.push(b'\n');
    out.write_all(&marker)
}

#[cfg(test)]
mod tests {
    #[test]
    fn first_redraw_is_a_start_marker_and_does_not_claim_a_completed_run() {
        let mut bytes = Vec::new();
        super::write_start_mark(&mut bytes, [1280.0, 800.0]).unwrap();
        assert_eq!(bytes.last(), Some(&b'\n'));
        let mark: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(mark["event"], "start");
        assert_eq!(mark["window"], serde_json::json!([1280.0, 800.0]));
        assert_eq!(mark["source"], "iced_redraw");
        assert!(mark.get("frames").is_none());
    }
}
