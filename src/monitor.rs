//! Windows system counters, sampled off the UI thread only while a card is visible.
use std::{
    collections::HashMap,
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{FILETIME, HWND},
        NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
        Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives},
        System::{
            Diagnostics::Debug::{
                GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
            },
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::GetSystemTimes,
            WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
        },
    },
};

const INTERVAL: Duration = Duration::from_secs(1);
const STORAGE_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy)]
pub struct Disk {
    pub letter: char,
    pub used: u64,
    pub total: u64,
}

#[derive(Default, Debug, PartialEq)]
pub enum Network {
    #[default]
    Waiting,
    Offline,
    Unavailable,
    Rate {
        down: u64,
        up: u64,
    },
}

#[derive(Default, Debug)]
pub struct Stats {
    pub cpu: Option<u32>,
    pub ram: Option<u32>,
    pub network: Network,
    pub disks: Option<Vec<Disk>>,
}

pub struct Monitor {
    requests: mpsc::SyncSender<()>,
    results: mpsc::Receiver<Stats>,
    requested: Option<Instant>,
    pub stats: Stats,
}

impl Monitor {
    pub fn new(hwnd: HWND) -> Self {
        let main = hwnd.0 as usize;
        let (requests, jobs) = mpsc::sync_channel(1);
        let (tx, results) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            // Suppress the system "insert a disk" dialog on this worker only.
            unsafe {
                let _ = SetThreadErrorMode(
                    THREAD_ERROR_MODE(GetThreadErrorMode()) | SEM_FAILCRITICALERRORS,
                    None,
                );
            }
            let mut last = None;
            let mut storage = None;
            for () in jobs {
                let mask = unsafe { GetLogicalDrives() };
                let (stamp, drives, disks) =
                    storage.get_or_insert_with(|| (Instant::now(), mask, read_disks(mask)));
                if *drives != mask || stamp.elapsed() >= STORAGE_INTERVAL {
                    *disks = read_disks(mask);
                    *stamp = Instant::now();
                    *drives = mask;
                }
                let now = Counters::read();
                let stats = now.sample(last.as_ref(), disks.clone());
                last = Some(now);
                if tx.send(stats).is_err() {
                    break;
                }
                crate::wake(main);
            }
        });
        Self {
            requests,
            results,
            requested: None,
            stats: Stats::default(),
        }
    }

    /// Never queue a backlog when a USB volume takes a long time to respond.
    pub fn poll(&mut self, active: bool) -> bool {
        if !active {
            self.requested = None;
            return false;
        }
        let updated = if let Ok(stats) = self.results.try_recv() {
            self.stats = stats;
            true
        } else {
            false
        };
        if self.requested.is_none_or(|last| last.elapsed() >= INTERVAL) {
            self.requested = Some(Instant::now());
            let _ = self.requests.try_send(());
        }
        updated
    }
}

fn read_disks(mask: u32) -> Vec<Disk> {
    (b'A'..=b'Z')
        .filter(|letter| mask & (1 << (letter - b'A')) != 0)
        .filter_map(|letter| {
            let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
            let mut total = 0;
            let mut free = 0;
            unsafe {
                let path = PCWSTR(root.as_ptr());
                if !matches!(GetDriveTypeW(path), DRIVE_FIXED | DRIVE_REMOVABLE) {
                    return None;
                }
                GetDiskFreeSpaceExW(path, None, Some(&mut total), Some(&mut free)).ok()?;
            }
            (total > 0).then(|| Disk {
                letter: char::from(letter),
                used: total.saturating_sub(free),
                total,
            })
        })
        .collect()
}

// Interface LUID -> cumulative (receive bytes, send bytes). Using a sum of
// counters before taking deltas would cause a spike whenever an adapter joins.
type Traffic = HashMap<u64, (u64, u64)>;

fn traffic() -> Option<Traffic> {
    let mut table = std::ptr::null_mut();
    unsafe {
        GetIfTable2(&mut table).ok().ok()?;
        if table.is_null() {
            return None;
        }
        // MIB_IF_TABLE2 ends with a variable-length array owned by IP Helper.
        let rows = std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        );
        // HardwareInterface is bit 0. Skip loopback, VPN and virtual switches
        // to avoid measuring the same transfer on two network layers.
        let mut traffic = Traffic::new();
        for row in rows {
            if row.OperStatus == IfOperStatusUp
                && row.InterfaceAndOperStatusFlags._bitfield & 1 != 0
                && !matches!(row.Type, IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL)
            {
                traffic.insert(row.InterfaceLuid.Value, (row.InOctets, row.OutOctets));
            }
        }
        FreeMibTable(table.cast());
        Some(traffic)
    }
}

struct Counters {
    time: Instant,
    cpu: Option<(u64, u64)>,
    net: Option<Traffic>,
}

impl Counters {
    fn read() -> Self {
        fn ticks(f: FILETIME) -> u64 {
            (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
        }
        let mut idle = FILETIME::default();
        let mut kernel = idle;
        let mut user = idle;
        let cpu = unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }
            .ok()
            .map(|_| (ticks(kernel) + ticks(user), ticks(idle)));
        let net = traffic();
        Self {
            time: Instant::now(),
            cpu,
            net,
        }
    }

    fn sample(&self, last: Option<&Self>, disks: Vec<Disk>) -> Stats {
        let mut mem = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let ram = unsafe { GlobalMemoryStatusEx(&mut mem) }
            .ok()
            .map(|_| mem.dwMemoryLoad);
        // After a long pause, wait for a fresh pair of samples.
        let last = last.filter(|p| self.time.duration_since(p.time) <= INTERVAL * 4);
        let cpu = self.cpu.zip(last.and_then(|p| p.cpu)).and_then(
            |((total, idle), (prev_total, prev_idle))| {
                let dt = total.checked_sub(prev_total)?;
                let busy = dt.saturating_sub(idle.checked_sub(prev_idle)?);
                (dt > 0).then(|| ((busy as f64 / dt as f64) * 100.).round() as u32)
            },
        );
        Stats {
            cpu,
            ram,
            network: self.speed(last),
            disks: Some(disks),
        }
    }

    fn speed(&self, last: Option<&Self>) -> Network {
        let Some(net) = &self.net else {
            return Network::Unavailable;
        };
        if net.is_empty() {
            return Network::Offline;
        }
        let Some(prev) = last else {
            return Network::Waiting;
        };
        let seconds = self.time.duration_since(prev.time).as_secs_f64();
        let Some(old) = prev.net.as_ref().filter(|_| seconds > 0.) else {
            return Network::Waiting;
        };
        let rates = net.iter().filter_map(|(id, &(rx, tx))| {
            let &(rx0, tx0) = old.get(id)?;
            Some((rx.checked_sub(rx0)?, tx.checked_sub(tx0)?))
        });
        let Some((rx, tx)) =
            rates.reduce(|(a, b), (c, d)| (a.saturating_add(c), b.saturating_add(d)))
        else {
            return Network::Waiting;
        };
        Network::Rate {
            down: (rx as f64 / seconds).round() as u64,
            up: (tx as f64 / seconds).round() as u64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_follow_elapsed_time_and_only_continuing_interfaces() {
        let time = Instant::now();
        let before = Counters {
            time,
            cpu: Some((1000, 300)),
            net: Some(Traffic::from([
                (1, (1110, 230)),
                (2, (30, 40)),
                (3, (30, 30)),
                (4, (84, 92)),
            ])),
        };
        let mut after = Counters {
            time: time + Duration::from_millis(1500),
            cpu: Some((1400, 600)),
            // 2 disconnected, 3 reset, 5 just joined.
            net: Some(Traffic::from([
                (1, (1410, 260)),
                (3, (0, 0)),
                (4, (234, 122)),
                (5, (88000, 90000)),
            ])),
        };
        let s = after.sample(Some(&before), vec![]);
        assert_eq!(s.cpu, Some(25));
        assert_eq!(s.network, Network::Rate { down: 300, up: 40 });
        after.time = time + Duration::from_secs(60);
        let resumed = after.sample(Some(&before), vec![]);
        assert_eq!(resumed.cpu, None);
        assert_eq!(resumed.network, Network::Waiting);
    }

    #[test]
    fn distinguish_initial_idle_offline_and_unavailable_networks() {
        let mut now = Counters {
            time: Instant::now(),
            cpu: None,
            net: Some(Traffic::from([(4, (5, 7))])),
        };
        assert_eq!(now.speed(None), Network::Waiting);
        let before = Counters {
            time: now.time,
            cpu: None,
            net: now.net.clone(),
        };
        now.time += INTERVAL;
        assert_eq!(now.speed(Some(&before)), Network::Rate { down: 0, up: 0 });
        now.net = Some(Traffic::from([(4, (1, 2))]));
        assert_eq!(now.speed(Some(&before)), Network::Waiting);
        now.net = Some(Traffic::new());
        assert_eq!(now.speed(Some(&before)), Network::Offline);
        now.net = None;
        assert_eq!(now.speed(Some(&before)), Network::Unavailable);
        assert!(read_disks(0).is_empty());
    }
}
