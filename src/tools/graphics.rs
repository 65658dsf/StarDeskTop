//! Aggregate process contributions to the same physical GPU engine, then
//! report the busiest engine. Adding unrelated engines can exceed 100%.
use super::*;
use std::{collections::HashMap, sync::mpsc};
use windows::{
    core::{w, PCWSTR},
    Win32::System::Performance::*,
};

struct Counter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}
impl Drop for Counter {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}
fn busiest(values: impl IntoIterator<Item = (String, f64)>) -> Option<(u32, String)> {
    let mut engines = HashMap::<String, f64>::new();
    for (name, percent) in values {
        if !percent.is_finite() || percent < 0. {
            continue;
        }
        let Some((_, id)) = name.split_once("_luid_") else {
            continue;
        };
        let id = id.split('#').next().unwrap_or_default();
        *engines.entry(id.into()).or_default() += percent;
    }
    let (id, rate) = engines.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let label = id.split_once("_engtype_").map_or("GPU", |(_, kind)| kind);
    Some((rate.round().min(100.) as u32, label.into()))
}
impl Counter {
    fn new() -> Option<Self> {
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                return None;
            }
            let mut obj = Self {
                query,
                counter: PDH_HCOUNTER::default(),
            };
            if PdhAddEnglishCounterW(
                obj.query,
                w!(r"\GPU Engine(*)\Utilization Percentage"),
                0,
                &mut obj.counter,
            ) != 0
            {
                return None;
            }
            Some(obj)
        }
    }
    fn sample(&self) -> Option<(u32, String)> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let (mut size, mut count) = (0, 0);
            if PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                None,
            ) != PDH_MORE_DATA
                || size == 0
                || size > 32 * 1024 * 1024
            {
                return None;
            }
            let mut buf = vec![
                PDH_FMT_COUNTERVALUE_ITEM_W::default();
                (size as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>())
            ];
            if PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                Some(buf.as_mut_ptr()),
            ) != 0
            {
                return None;
            }
            busiest(buf.iter().take(count as usize).filter_map(|item| {
                if item.FmtValue.CStatus > 1 || item.szName.is_null() {
                    return None;
                }
                Some((
                    item.szName.to_string().ok()?,
                    item.FmtValue.Anonymous.doubleValue,
                ))
            }))
        }
    }
}
type Sample = Option<(u32, String)>;
#[derive(Default)]
pub struct Graphics {
    pub sample: Sample,
    next: Option<Instant>,
    worker: Option<(mpsc::SyncSender<()>, mpsc::Receiver<Sample>)>,
}
impl Graphics {
    pub fn poll(
        &mut self,
        active: bool,
        hwnd: usize,
        workers: &mut crate::workers::Workers,
    ) -> bool {
        if !active {
            if self.worker.is_some() {
                *self = Self::default();
            }
            return false;
        }
        let (request, results) = self.worker.get_or_insert_with(|| {
            let (request, rx) = mpsc::sync_channel(1);
            let (send, results) = mpsc::channel();
            workers.spawn(move |closing| {
                let counter = Counter::new();
                while let Ok(()) = rx.recv() {
                    if closing.requested() {
                        break;
                    }
                    if send
                        .send(counter.as_ref().and_then(Counter::sample))
                        .is_err()
                    {
                        break;
                    }
                    crate::wake(hwnd);
                }
            });
            (request, results)
        });
        if self.next.is_none_or(|v| Instant::now() >= v) {
            let _ = request.try_send(());
            self.next = Some(Instant::now() + Duration::from_secs(1));
        }
        if let Ok(sample) = results.try_recv() {
            self.sample = sample;
            return true;
        }
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires a GPU driver with Windows performance counters"]
    fn gpu_live() -> Result<()> {
        let counter = Counter::new().ok_or_else(|| anyhow::anyhow!("GPU counters unavailable"))?;
        let _ = counter.sample();
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(500));
            if let Some((percent, label)) = counter.sample() {
                assert!(percent <= 100 && !label.is_empty());
                println!("GPU utilization {percent}% ({label})");
                return Ok(());
            }
        }
        anyhow::bail!("The driver returned no samples")
    }
    #[test]
    fn aggregates_per_engine_not_per_process() {
        let peak = busiest([
            ("pid_42_luid_A_eng_1_engtype_3D".into(), 35.),
            ("pid_5_luid_A_eng_1_engtype_3D".into(), 30.),
            ("pid_5_luid_A_eng_2_engtype_Copy".into(), 60.),
            ("pid_23_luid_B_eng_1_engtype_3D".into(), 52.),
        ]);
        assert_eq!(peak, Some((65, "3D".into())));
        assert!(busiest([]).is_none());
    }
}
