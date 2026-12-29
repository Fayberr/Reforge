//! Per-process TCP network throughput tracking.
//!
//! The connection key, totals, and delta computation are portable and tested on any host. On
//! Windows, `PerProcNetCollector` uses `GetExtendedTcpTable` and TCP EStats (`DataBytesIn` /
//! `DataBytesOut`) to attribute established IPv4 TCP traffic to owning PIDs. When running
//! non-elevated and EStats returns `ERROR_ACCESS_DENIED`, the collector marks itself disabled and
//! short-circuits cleanly with an empty map on subsequent samples.

use std::collections::HashMap;

/// Normalized 4-tuple key identifying one TCP connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TcpConnKey {
    pub local_addr: [u8; 16],
    pub local_port: u16,
    pub remote_addr: [u8; 16],
    pub remote_port: u16,
    pub is_v6: bool,
}

impl TcpConnKey {
    /// Construct an IPv4 connection key from 4-byte addresses and host-order ports.
    pub fn ipv4(
        local_addr: [u8; 4],
        local_port: u16,
        remote_addr: [u8; 4],
        remote_port: u16,
    ) -> Self {
        let mut local = [0u8; 16];
        let mut remote = [0u8; 16];
        local[..4].copy_from_slice(&local_addr);
        remote[..4].copy_from_slice(&remote_addr);
        Self {
            local_addr: local,
            local_port,
            remote_addr: remote,
            remote_port,
            is_v6: false,
        }
    }
}

/// Cumulative byte counters for one TCP connection and its owning PID.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TcpConnTotals {
    pub pid: u32,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// Compute per-PID throughput in bytes/sec from two snapshots of per-connection byte totals.
///
/// Connections that are new in `cur`, reused by a different PID, or sampled with a non-positive or
/// non-finite `dt_secs` are skipped. Counter resets on the same PID saturate to zero.
pub fn compute_per_pid_net_bps(
    prev: &HashMap<TcpConnKey, TcpConnTotals>,
    cur: &HashMap<TcpConnKey, TcpConnTotals>,
    dt_secs: f64,
) -> HashMap<u32, f64> {
    let mut out = HashMap::new();
    if dt_secs <= 0.0 || !dt_secs.is_finite() {
        return out;
    }

    for (key, cur_totals) in cur {
        let Some(prev_totals) = prev.get(key) else {
            continue;
        };
        if prev_totals.pid != cur_totals.pid {
            continue;
        }
        let delta_in = cur_totals.bytes_in.saturating_sub(prev_totals.bytes_in);
        let delta_out = cur_totals.bytes_out.saturating_sub(prev_totals.bytes_out);
        let delta = delta_in.saturating_add(delta_out);
        if delta > 0 {
            let bps = delta as f64 / dt_secs;
            *out.entry(cur_totals.pid).or_insert(0.0) += bps;
        }
    }
    out
}

#[cfg(windows)]
mod win_impl {
    use std::collections::{HashMap, HashSet};
    use std::mem::{offset_of, size_of};
    use std::time::Instant;

    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
    use windows::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetPerTcpConnectionEStats, MIB_TCP_STATE_ESTAB, MIB_TCPROW_LH,
        MIB_TCPROW_LH_0, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, SetPerTcpConnectionEStats,
        TCP_ESTATS_DATA_ROD_v0, TCP_ESTATS_DATA_RW_v0, TCP_TABLE_OWNER_PID_ALL,
        TcpConnectionEstatsData,
    };

    use super::{TcpConnKey, TcpConnTotals, compute_per_pid_net_bps};

    const AF_INET: u32 = 2;

    /// Collects per-process IPv4 TCP throughput using Windows TCP EStats.
    pub struct PerProcNetCollector {
        prev: HashMap<TcpConnKey, TcpConnTotals>,
        prev_time: Option<Instant>,
        enabled_conns: HashSet<TcpConnKey>,
        table_buf: Vec<u64>,
        denied: bool,
    }

    impl Default for PerProcNetCollector {
        fn default() -> Self {
            Self::new()
        }
    }

    impl PerProcNetCollector {
        pub fn new() -> Self {
            Self {
                prev: HashMap::new(),
                prev_time: None,
                enabled_conns: HashSet::new(),
                table_buf: Vec::new(),
                denied: false,
            }
        }

        /// Returns `true` if EStats collection was denied (typically non-elevated).
        pub fn is_denied(&self) -> bool {
            self.denied
        }

        /// Sample established IPv4 TCP connections and return per-PID bytes/sec since the
        /// previous call.
        pub fn sample(&mut self, now: Instant) -> HashMap<u32, f64> {
            if self.denied {
                return HashMap::new();
            }

            let mut size = (self.table_buf.len() * size_of::<u64>()) as u32;
            if size == 0 {
                // SAFETY: sizing pass with `None` buffer and valid `size` out pointer.
                let err = unsafe {
                    GetExtendedTcpTable(None, &mut size, false, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0)
                };
                if err != ERROR_INSUFFICIENT_BUFFER.0 && err != NO_ERROR.0 {
                    return HashMap::new();
                }
                if size == 0 {
                    return HashMap::new();
                }
                self.table_buf
                    .resize((size as usize).div_ceil(size_of::<u64>()) + 16, 0);
            }

            let actual_bytes = loop {
                size = (self.table_buf.len() * size_of::<u64>()) as u32;
                // SAFETY: `self.table_buf` is 8-byte aligned and writable for `size` bytes.
                let err = unsafe {
                    GetExtendedTcpTable(
                        Some(self.table_buf.as_mut_ptr().cast()),
                        &mut size,
                        false,
                        AF_INET,
                        TCP_TABLE_OWNER_PID_ALL,
                        0,
                    )
                };
                if err == NO_ERROR.0 {
                    break size as usize;
                }
                if err == ERROR_INSUFFICIENT_BUFFER.0 {
                    let needed_u64 = (size as usize).div_ceil(size_of::<u64>()) + 16;
                    if needed_u64 <= self.table_buf.len() {
                        self.table_buf.resize(self.table_buf.len() * 2, 0);
                    } else {
                        self.table_buf.resize(needed_u64, 0);
                    }
                    continue;
                }
                return HashMap::new();
            };

            if actual_bytes < offset_of!(MIB_TCPTABLE_OWNER_PID, table) {
                return HashMap::new();
            }

            let table_ptr = self.table_buf.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
            // SAFETY: `self.table_buf` holds at least the header of `MIB_TCPTABLE_OWNER_PID` and
            // is 8-byte aligned (alignment >= 4).
            let num_entries = unsafe { (*table_ptr).dwNumEntries } as usize;
            let header_size = offset_of!(MIB_TCPTABLE_OWNER_PID, table);
            let max_entries =
                actual_bytes.saturating_sub(header_size) / size_of::<MIB_TCPROW_OWNER_PID>();
            let count = num_entries.min(max_entries);

            // SAFETY: `GetExtendedTcpTable` populated `count` contiguous `MIB_TCPROW_OWNER_PID`
            // entries starting at `table`, all within `actual_bytes`.
            let rows = unsafe { std::slice::from_raw_parts((*table_ptr).table.as_ptr(), count) };

            let mut cur: HashMap<TcpConnKey, TcpConnTotals> = HashMap::with_capacity(count);
            let mut active_keys: HashSet<TcpConnKey> = HashSet::with_capacity(count);

            for row in rows {
                if row.dwState != MIB_TCP_STATE_ESTAB.0 as u32 {
                    continue;
                }
                let key = TcpConnKey::ipv4(
                    row.dwLocalAddr.to_ne_bytes(),
                    u16::from_be(row.dwLocalPort as u16),
                    row.dwRemoteAddr.to_ne_bytes(),
                    u16::from_be(row.dwRemotePort as u16),
                );
                active_keys.insert(key);

                let estats_row = MIB_TCPROW_LH {
                    Anonymous: MIB_TCPROW_LH_0 {
                        dwState: row.dwState,
                    },
                    dwLocalAddr: row.dwLocalAddr,
                    dwLocalPort: row.dwLocalPort,
                    dwRemoteAddr: row.dwRemoteAddr,
                    dwRemotePort: row.dwRemotePort,
                };

                if !self.enabled_conns.contains(&key) {
                    let rw = TCP_ESTATS_DATA_RW_v0 {
                        EnableCollection: 1,
                    };
                    let rw_bytes = [rw.EnableCollection];
                    // SAFETY: `estats_row` is a valid `MIB_TCPROW_LH` and `rw_bytes` holds a
                    // `TCP_ESTATS_DATA_RW_v0` (1 byte).
                    let err = unsafe {
                        SetPerTcpConnectionEStats(
                            &estats_row,
                            TcpConnectionEstatsData,
                            &rw_bytes,
                            0,
                            0,
                        )
                    };
                    if err == ERROR_ACCESS_DENIED.0 {
                        self.denied = true;
                        self.enabled_conns.clear();
                        self.prev.clear();
                        self.prev_time = None;
                        return HashMap::new();
                    }
                    if err != NO_ERROR.0 {
                        continue;
                    }
                    self.enabled_conns.insert(key);
                }

                let mut rod = TCP_ESTATS_DATA_ROD_v0::default();
                let rod_len = size_of::<TCP_ESTATS_DATA_ROD_v0>();
                // SAFETY: `rod` is zero-initialized via `Default::default()` (no uninitialized
                // padding bytes) and exclusively borrowed for `rod_len` bytes.
                let rod_bytes = unsafe {
                    std::slice::from_raw_parts_mut(
                        std::ptr::from_mut(&mut rod).cast::<u8>(),
                        rod_len,
                    )
                };
                // SAFETY: `estats_row` is a valid `MIB_TCPROW_LH` and `rod_bytes` is sized for
                // `TCP_ESTATS_DATA_ROD_v0` (version 0).
                let err = unsafe {
                    GetPerTcpConnectionEStats(
                        &estats_row,
                        TcpConnectionEstatsData,
                        None,
                        0,
                        None,
                        0,
                        Some(rod_bytes),
                        0,
                    )
                };
                if err == ERROR_ACCESS_DENIED.0 {
                    self.denied = true;
                    self.enabled_conns.clear();
                    self.prev.clear();
                    self.prev_time = None;
                    return HashMap::new();
                }
                if err != NO_ERROR.0 {
                    continue;
                }

                cur.insert(
                    key,
                    TcpConnTotals {
                        pid: row.dwOwningPid,
                        bytes_in: rod.DataBytesIn,
                        bytes_out: rod.DataBytesOut,
                    },
                );
            }

            self.enabled_conns.retain(|k| active_keys.contains(k));

            let bps = match self.prev_time {
                Some(prev_time) => {
                    let dt = now.saturating_duration_since(prev_time).as_secs_f64();
                    compute_per_pid_net_bps(&self.prev, &cur, dt)
                }
                None => HashMap::new(),
            };

            self.prev = cur;
            self.prev_time = Some(now);
            bps
        }
    }
}

#[cfg(windows)]
pub use win_impl::PerProcNetCollector;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_per_pid_net_bps_aggregates_multiple_connections() {
        let k1 = TcpConnKey::ipv4([127, 0, 0, 1], 50000, [10, 0, 0, 1], 443);
        let k2 = TcpConnKey::ipv4([127, 0, 0, 1], 50001, [10, 0, 0, 2], 443);
        let k3 = TcpConnKey::ipv4([127, 0, 0, 1], 50002, [10, 0, 0, 3], 80);

        let mut prev = HashMap::new();
        prev.insert(
            k1,
            TcpConnTotals {
                pid: 100,
                bytes_in: 1_000,
                bytes_out: 500,
            },
        );
        prev.insert(
            k2,
            TcpConnTotals {
                pid: 100,
                bytes_in: 200,
                bytes_out: 300,
            },
        );
        prev.insert(
            k3,
            TcpConnTotals {
                pid: 200,
                bytes_in: 4_000,
                bytes_out: 1_000,
            },
        );

        let mut cur = HashMap::new();
        cur.insert(
            k1,
            TcpConnTotals {
                pid: 100,
                bytes_in: 3_000,
                bytes_out: 1_500,
            },
        );
        cur.insert(
            k2,
            TcpConnTotals {
                pid: 100,
                bytes_in: 700,
                bytes_out: 800,
            },
        );
        cur.insert(
            k3,
            TcpConnTotals {
                pid: 200,
                bytes_in: 4_000,
                bytes_out: 1_000,
            },
        );

        // PID 100: (2000 + 1000) + (500 + 500) = 4000 bytes / 2.0 s = 2000.0 B/s
        // PID 200: 0 delta -> omitted
        let bps = compute_per_pid_net_bps(&prev, &cur, 2.0);
        assert_eq!(bps.len(), 1);
        assert!((bps[&100] - 2_000.0).abs() < 0.01);
        assert!(!bps.contains_key(&200));
    }

    #[test]
    fn compute_per_pid_net_bps_skips_new_and_reused_pid_tuples() {
        let k_reused = TcpConnKey::ipv4([192, 168, 1, 10], 51000, [1, 1, 1, 1], 443);
        let k_new = TcpConnKey::ipv4([192, 168, 1, 10], 51001, [8, 8, 8, 8], 443);

        let mut prev = HashMap::new();
        prev.insert(
            k_reused,
            TcpConnTotals {
                pid: 111,
                bytes_in: 100,
                bytes_out: 100,
            },
        );

        let mut cur = HashMap::new();
        cur.insert(
            k_reused,
            TcpConnTotals {
                pid: 222,
                bytes_in: 9_000,
                bytes_out: 9_000,
            },
        );
        cur.insert(
            k_new,
            TcpConnTotals {
                pid: 333,
                bytes_in: 500,
                bytes_out: 500,
            },
        );

        assert!(compute_per_pid_net_bps(&prev, &cur, 1.0).is_empty());
    }

    #[test]
    fn compute_per_pid_net_bps_handles_counter_reset_and_bad_dt() {
        let k = TcpConnKey::ipv4([10, 0, 0, 5], 12345, [10, 0, 0, 6], 443);
        let mut prev = HashMap::new();
        prev.insert(
            k,
            TcpConnTotals {
                pid: 42,
                bytes_in: 5_000,
                bytes_out: 2_000,
            },
        );
        let mut cur = HashMap::new();
        cur.insert(
            k,
            TcpConnTotals {
                pid: 42,
                bytes_in: 1_000,
                bytes_out: 2_500,
            },
        );

        // Counter reset on bytes_in saturates to 0; bytes_out delta = 500 over 0.5 s = 1000 B/s.
        let bps = compute_per_pid_net_bps(&prev, &cur, 0.5);
        assert!((bps[&42] - 1_000.0).abs() < 0.01);

        assert!(compute_per_pid_net_bps(&prev, &cur, 0.0).is_empty());
        assert!(compute_per_pid_net_bps(&prev, &cur, -1.0).is_empty());
        assert!(compute_per_pid_net_bps(&prev, &cur, f64::NAN).is_empty());
        assert!(compute_per_pid_net_bps(&prev, &cur, f64::INFINITY).is_empty());
    }
}
