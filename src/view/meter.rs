//! Optional, in-memory counters for the main swap chain. Never request a redraw.
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct FrameMeter {
    id: String,
    previous: Option<(Instant, u64)>,
    gaps: Vec<Duration>,
    samples: usize,
    elapsed: Duration,
    report: String,
}
impl FrameMeter {
    pub fn reset(&mut self) {
        self.previous = None;
        self.gaps.clear();
        self.samples = 0;
        self.elapsed = Duration::ZERO;
        self.report.clear();
    }
    pub fn record(&mut self, now: Instant, id: &str, frame: u64) {
        if self.id != id {
            self.reset();
            id.clone_into(&mut self.id);
        }
        let Some((last, n)) = self.previous.replace((now, frame)) else {
            return;
        };
        let gap = now.saturating_duration_since(last);
        self.gaps.push(gap);
        self.elapsed += gap;
        // Redrawing a button or an animation doesn't advance the video.
        self.samples += usize::from(frame != n);
        if self.elapsed >= Duration::from_secs(1) {
            let hz = 1. / self.elapsed.as_secs_f64();
            let frames = self.gaps.len();
            let p95 = self
                .gaps
                .select_nth_unstable((frames * 95).div_ceil(100) - 1)
                .1;
            self.report = format!(
                "窗口 {:.0} FPS   ·   预览 {:.0} FPS   ·   P95 {:.1} ms",
                frames as f64 * hz,
                self.samples as f64 * hz,
                p95.as_secs_f64() * 1000.
            );
            self.samples = 0;
            self.gaps.clear();
            self.elapsed = Duration::ZERO;
        }
    }

    pub fn label(&self, id: &str) -> &str {
        if self.id != id || self.report.is_empty() {
            "正在测量帧率   ·   按 F3 隐藏"
        } else {
            &self.report
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_presented_samples_separately_from_ui_frames() {
        let mut meter = FrameMeter::default();
        let now = Instant::now();
        for i in 0..=120 {
            meter.record(
                now + Duration::from_nanos(i * 1_000_000_000 / 120),
                "a",
                i / 2,
            );
        }
        assert_eq!(
            meter.label("a"),
            "窗口 120 FPS   ·   预览 60 FPS   ·   P95 8.3 ms"
        );
        assert!(!meter.label("b").contains("120 FPS"));
        meter.reset();
        assert!(!meter.label("a").contains("60 FPS"));
    }
}
