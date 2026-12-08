//! Synchronizer MTBF estimate and ranking.
//!
//! MTBF = exp(t_r / tau) / (T0 * f_clk * f_data), with the resolution time
//! t_r = (stages - 1) * T_clk (the full extra cycles of the chain), f_data the
//! source toggle rate (a fraction of the source clock, or of the destination
//! clock for unclocked sources). Computed in log10 to stay finite.

use crate::{CdcResult, Finding};
use q3acdc_base::Hasher128;
use q3acdc_domain::Domains;
use q3acdc_text::Diag;

#[derive(Clone, Debug)]
pub struct MtbfParams {
    /// Metastability resolution time constant (ps).
    pub tau_ps: f64,
    /// Metastability window (ps).
    pub t0_ps: f64,
    /// Data toggle rate as a fraction of the source clock frequency.
    pub toggle_rate: f64,
    /// Report CDC-T01 below this MTBF (years).
    pub min_years: f64,
}

impl Default for MtbfParams {
    fn default() -> Self {
        MtbfParams {
            tau_ps: 20.0,
            t0_ps: 100.0,
            toggle_rate: 0.1,
            min_years: 1000.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct MtbfEntry {
    pub source: String,
    pub dest: String,
    pub source_clock: String,
    pub dest_clock: String,
    pub stages: u32,
    /// log10 of the MTBF in years.
    pub log10_years: f64,
}

const LOG10_SECONDS_PER_YEAR: f64 = 7.498_970_004_336_019; // log10(31_557_600)

pub fn estimate(cdc: &CdcResult, d: &Domains, p: &MtbfParams) -> (Vec<MtbfEntry>, Vec<Finding>) {
    let mut v = Vec::new();
    for x in &cdc.crossings {
        if x.stages < 2 || !matches!(x.scheme, Some("nff" | "lib_sync")) {
            continue;
        }
        let Some(dk) = d.clock_id(&x.dest_clock) else {
            continue;
        };
        let Some(tc) = d.clocks[dk as usize].period_ps.filter(|&t| t > 0) else {
            continue;
        };
        let tc = tc as f64;
        let fc = 1e12 / tc;
        let fsrc = d
            .clock_id(&x.source_clock)
            .and_then(|k| d.clocks[k as usize].period_ps)
            .filter(|&t| t > 0)
            .map(|t| 1e12 / t as f64)
            .unwrap_or(fc);
        let fd = (fsrc * p.toggle_rate).max(1e-30);
        let tr = (x.stages - 1) as f64 * tc;
        let log10_s =
            (tr / p.tau_ps) * std::f64::consts::LOG10_E - (p.t0_ps * 1e-12 * fc * fd).log10();
        v.push(MtbfEntry {
            source: x.source.clone(),
            dest: x.dest.clone(),
            source_clock: x.source_clock.clone(),
            dest_clock: x.dest_clock.clone(),
            stages: x.stages,
            log10_years: log10_s - LOG10_SECONDS_PER_YEAR,
        });
    }
    v.sort_by(|a, b| {
        a.log10_years
            .total_cmp(&b.log10_years)
            .then(a.dest.cmp(&b.dest))
            .then(a.source.cmp(&b.source))
    });
    let lim = p.min_years.max(1e-30).log10();
    let mut f = Vec::new();
    for e in v.iter().filter(|e| e.log10_years < lim) {
        let mut h = Hasher128::new();
        for s in ["CDC-T01", &e.source, &e.dest] {
            h.write_str(s);
        }
        f.push(Finding {
            diag: Diag::warning("CDC-T01", q3acdc_text::Loc::none(), format!("synchronizer '{}' ({} stages at {}) has an estimated MTBF of 1e{:.1} years, below 1e{:.1}", e.dest, e.stages, e.dest_clock, e.log10_years, lim))
                .with_objects(vec![e.source.clone(), e.dest.clone()]),
            group: Some(h.finish()),
            waiver: None,
        });
    }
    (v, f)
}
