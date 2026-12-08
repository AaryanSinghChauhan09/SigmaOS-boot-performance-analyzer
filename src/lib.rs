#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-boot-performance-analyzer — real boot timing analysis.
//!
//! Wraps `systemd-analyze` (blame, summary, critical-chain) and
//! exposes parsed results. `boot_analyzer` provides the in-memory
//! recording model; `systemd_analyze` is the live backend.

pub mod boot_analyzer;
pub mod systemd_analyze;
