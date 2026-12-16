//! Plugin configuration, parsed from the host's validated `config_json`.
//!
//! The field names and types mirror the `[config.*]` tables of the plugin's
//! `foch-plugin.toml` one for one. The host validates the manifest schema;
//! parsing here still merges defaults so a missing key never aborts the
//! plugin, and an unexpected shape leaves it in observe-only mode.

use serde_json::{Map, Value};

use crate::policy;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
	/// Read and log the trade graph every month; never mutate.
	Observe,
	/// Toggle one configured node's outgoing edges every month, to prove the
	/// mutation primitive end to end.
	ForceToggle,
	/// Run the wealth-gradient policy.
	Policy,
}

impl Mode {
	fn parse(text: &str) -> Option<Self> {
		match text {
			"observe" => Some(Self::Observe),
			"force_toggle" => Some(Self::ForceToggle),
			"policy" => Some(Self::Policy),
			_ => None,
		}
	}
}

/// How the per-node sink signal is derived from the members' tax:
/// the per-province mean (wealth intensity) or the raw sum (mass).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SinkBasis {
	Mean,
	Sum,
}

impl SinkBasis {
	fn parse(text: &str) -> Option<Self> {
		match text {
			"mean" => Some(Self::Mean),
			"sum" => Some(Self::Sum),
			_ => None,
		}
	}
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
	/// Master switch; `false` leaves the plugin an inert observer.
	pub enabled: bool,
	pub mode: Mode,
	/// Engine node name for `force_toggle`, e.g. `Great Lakes`.
	pub force_node: String,
	/// Write the monthly observer dump to the plugin log directory.
	pub observer_log: bool,
	/// Tax intensity (thousandths) at which a node absorbs half of what
	/// pools in it; higher means only richer nodes sink.
	/// Trade power (thousandths) at which a partner doubles its relay
	/// attractiveness; higher flattens hub preference.
	pub relay_ref: i64,
	/// An edge whose net flow is below this percent of its source's pool
	/// counts as carrying nothing.
	pub flow_epsilon_pct: i64,
	/// A closed edge reopens only above this percent of the pool.
	pub reopen_pct: i64,
	/// Consecutive months of sustained evidence before an edge flips.
	pub evidence_months: u32,
	/// Sink signal basis: per-province mean tax (intensity) or raw sum.
	pub sink_basis: SinkBasis,
	/// Edge flips the whole graph may apply per month.
	pub max_flips_total: usize,
	/// Pay the role incomes: transit fees on forwarded volume and source
	/// bounties on exported local injection, shared among the countries
	/// holding trade power in each node.
	pub transit_fee: bool,
	/// The transit pool is this percent of the volume the node forwards
	/// for others (the trade-power role's income).
	pub transit_fee_pct: i64,
	/// The source bounty is this percent of the local injection that
	/// leaves the node (the production role's income).
	pub source_fee_pct: i64,
}

impl Default for Config {
	fn default() -> Self {
		let params = policy::Params::default();
		Self {
			enabled: true,
			mode: Mode::Policy,
			force_node: "Great Lakes".to_string(),
			observer_log: true,
			sink_basis: SinkBasis::Mean,
			relay_ref: params.relay_ref,
			flow_epsilon_pct: params.flow_epsilon_pct,
			reopen_pct: params.reopen_pct,
			evidence_months: params.evidence_months,
			max_flips_total: params.max_flips_total,
			transit_fee: true,
			transit_fee_pct: DEFAULT_TRANSIT_FEE_PCT,
			source_fee_pct: DEFAULT_SOURCE_FEE_PCT,
		}
	}
}

/// The share of a node's monthly net through-flow that becomes the
/// transit fee pool: a fifth by default, so passing trade pays the
/// middlemen without draining the flow it rewards.
pub const DEFAULT_TRANSIT_FEE_PCT: i64 = 20;
pub const DEFAULT_SOURCE_FEE_PCT: i64 = 20;

impl Config {
	/// Parse the host's JSON object over the defaults. A shape the manifest
	/// schema should already have rejected downgrades to observe-only.
	pub fn from_json(text: &[u8]) -> Self {
		Self::parse(text).unwrap_or_else(Self::observe_only)
	}

	/// `None` for any malformed input: unparsable JSON, a non-object, a key
	/// of the wrong type, an enum name the schema does not list, or a
	/// threshold out of its band. A missing key keeps its default.
	fn parse(text: &[u8]) -> Option<Self> {
		let value = serde_json::from_slice::<Value>(text).ok()?;
		let object = value.as_object()?;
		let mut config = Self::default();
		if let Some(enabled) = field(object, "enabled", Value::as_bool)? {
			config.enabled = enabled;
		}
		// A mode the schema does not name is a hand-edited mistake; fail
		// safe into observe-only rather than guessing.
		if let Some(mode) = field(object, "mode", |v| v.as_str().and_then(Mode::parse))? {
			config.mode = mode;
		}
		if let Some(node) = field(object, "force_node", Value::as_str)?
			.map(str::trim)
			.filter(|node| !node.is_empty() && node.chars().all(|c| !c.is_control()))
		{
			// Display names carry spaces and non-ASCII ("Great Lakes",
			// "Lübeck"), so the guard only rejects emptiness and control
			// characters; the lookup itself compares case-insensitively.
			config.force_node = node.to_string();
		}
		if let Some(log) = field(object, "observer_log", Value::as_bool)? {
			config.observer_log = log;
		}
		if let Some(basis) = field(object, "sink_basis", |v| {
			v.as_str().and_then(SinkBasis::parse)
		})? {
			config.sink_basis = basis;
		}
		for (key, target) in [
			("relay_ref", &mut config.relay_ref),
			("flow_epsilon_pct", &mut config.flow_epsilon_pct),
			("reopen_pct", &mut config.reopen_pct),
			("transit_fee_pct", &mut config.transit_fee_pct),
			("source_fee_pct", &mut config.source_fee_pct),
		] {
			if let Some(number) = field(object, key, Value::as_i64)? {
				*target = number;
			}
		}
		if let Some(months) = field(object, "evidence_months", |v| {
			v.as_u64().and_then(|months| u32::try_from(months).ok())
		})? {
			config.evidence_months = months;
		}
		if let Some(total) = field(object, "max_flips_total", Value::as_u64)? {
			config.max_flips_total = total.min(usize::MAX as u64) as usize;
		}
		if let Some(fee) = field(object, "transit_fee", Value::as_bool)? {
			config.transit_fee = fee;
		}
		if !(0..=100).contains(&config.transit_fee_pct)
			|| !(0..=100).contains(&config.source_fee_pct)
		{
			return None;
		}
		policy::Params::from(config.clone()).validate().ok()?;
		Some(config)
	}

	fn observe_only() -> Self {
		Self {
			enabled: false,
			mode: Mode::Observe,
			..Self::default()
		}
	}
}

/// `Some(None)` for an absent key, `Some(Some(value))` for one that reads
/// as `T`, and `None` for a present key of the wrong shape.
fn field<'a, T>(
	object: &'a Map<String, Value>,
	key: &str,
	read: impl FnOnce(&'a Value) -> Option<T>,
) -> Option<Option<T>> {
	match object.get(key) {
		None => Some(None),
		Some(value) => read(value).map(Some),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_default_runs_the_policy() {
		let config = Config::default();
		assert!(config.enabled);
		assert_eq!(config.mode, Mode::Policy);
	}

	#[test]
	fn empty_input_keeps_defaults() {
		let config = Config::from_json(b"{}");
		assert_eq!(config, Config::default());
		assert_eq!(config.mode, Mode::Policy);
	}

	#[test]
	fn an_explicit_observe_mode_stays_enabled() {
		let config = Config::from_json(br#"{"mode":"observe"}"#);
		assert!(config.enabled);
		assert_eq!(config.mode, Mode::Observe);
	}

	#[test]
	fn known_keys_override_defaults() {
		let config = Config::from_json(
			br#"{"mode":"policy","relay_ref":5000,"force_node":"beijing_trade_node"}"#,
		);
		assert_eq!(config.mode, Mode::Policy);
		assert_eq!(config.relay_ref, 5000);
		assert_eq!(config.force_node, "beijing_trade_node");
	}

	#[test]
	fn garbage_input_downgrades_to_observe_only() {
		for bad in [
			r#"{"mode":"nonsense"}"#,
			r#"{"mode":42}"#,
			"not json",
			r#"{"mode":"policy""#,
			"[]",
		] {
			let config = Config::from_json(bad.as_bytes());
			assert!(!config.enabled, "{bad}");
			assert_eq!(config.mode, Mode::Observe, "{bad}");
		}
	}

	#[test]
	fn fee_rates_outside_their_band_downgrade_to_observe_only() {
		for bad in [
			r#"{"transit_fee_pct":101}"#,
			r#"{"transit_fee_pct":-1}"#,
			r#"{"source_fee_pct":101}"#,
		] {
			let config = Config::from_json(bad.as_bytes());
			assert!(!config.enabled, "{bad}");
			assert_eq!(config.mode, Mode::Observe, "{bad}");
		}
		assert!(Config::from_json(br#"{"transit_fee_pct":0,"source_fee_pct":100}"#).enabled);
	}

	#[test]
	fn an_unknown_sink_basis_downgrades_to_observe_only() {
		let config = Config::from_json(br#"{"sink_basis":"vibes"}"#);
		assert!(!config.enabled);
		assert_eq!(config.mode, Mode::Observe);
	}

	#[test]
	fn a_wrongly_typed_value_downgrades_to_observe_only() {
		for bad in [
			r#"{"enabled":"false"}"#,
			r#"{"observer_log":1}"#,
			r#"{"force_node":7}"#,
			r#"{"relay_ref":"3000"}"#,
			r#"{"flow_epsilon_pct":2.5}"#,
			r#"{"max_flips_total":-1}"#,
			r#"{"transit_fee":"yes"}"#,
			r#"{"source_fee_pct":null}"#,
		] {
			let config = Config::from_json(bad.as_bytes());
			assert!(!config.enabled, "{bad}");
			assert_eq!(config.mode, Mode::Observe, "{bad}");
		}
	}

	#[test]
	fn every_presets_evidence_months_reaches_the_config() {
		// gentle, standard, assertive in tools/presets.py.
		for months in [12, 6, 4] {
			let text = format!(r#"{{"mode":"policy","evidence_months":{months}}}"#);
			let config = Config::from_json(text.as_bytes());
			assert!(config.enabled, "{months}");
			assert_eq!(config.mode, Mode::Policy, "{months}");
			assert_eq!(config.evidence_months, months);
		}
		for months in [1, 60] {
			let text = format!(r#"{{"evidence_months":{months}}}"#);
			assert_eq!(Config::from_json(text.as_bytes()).evidence_months, months);
		}
	}

	#[test]
	fn a_missing_evidence_months_keeps_six() {
		assert_eq!(Config::from_json(b"{}").evidence_months, 6);
		assert_eq!(Config::default().evidence_months, 6);
	}

	#[test]
	fn a_bad_evidence_months_downgrades_to_observe_only() {
		for bad in [
			r#"{"evidence_months":"6"}"#,
			r#"{"evidence_months":6.5}"#,
			r#"{"evidence_months":null}"#,
			r#"{"evidence_months":-1}"#,
			r#"{"evidence_months":0}"#,
			r#"{"evidence_months":61}"#,
			r#"{"evidence_months":4294967296}"#,
		] {
			let config = Config::from_json(bad.as_bytes());
			assert!(!config.enabled, "{bad}");
			assert_eq!(config.mode, Mode::Observe, "{bad}");
		}
	}

	#[test]
	fn crossed_thresholds_downgrade_to_observe_only() {
		for bad in [
			r#"{"reopen_pct":0}"#,
			r#"{"relay_ref":0}"#,
			r#"{"flow_epsilon_pct":51}"#,
			r#"{"reopen_pct":101}"#,
			r#"{"max_flips_total":0}"#,
		] {
			let config = Config::from_json(bad.as_bytes());
			assert!(!config.enabled, "{bad}");
			assert_eq!(config.mode, Mode::Observe, "{bad}");
		}
	}

	#[test]
	fn a_node_name_accepts_spaces_and_unicode_but_not_controls() {
		// Display names carry spaces and non-ASCII ("Great Lakes",
		// "Lübeck"); only emptiness and control characters are rejected.
		let config = Config::from_json("{\"force_node\":\"Great Lakes\"}".as_bytes());
		assert_eq!(config.force_node, "Great Lakes");
		let config = Config::from_json("{\"force_node\":\"Lübeck\"}".as_bytes());
		assert_eq!(config.force_node, "Lübeck");
		let config = Config::from_json(br#"{"force_node":"bad	name"}"#);
		assert_eq!(config.force_node, Config::default().force_node);
		let config = Config::from_json(br#"{"force_node":"   "}"#);
		assert_eq!(config.force_node, Config::default().force_node);
	}
}
