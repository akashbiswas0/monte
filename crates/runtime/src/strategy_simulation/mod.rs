//! Library entrypoint for the `strategy_simulation` CLI.
//!
//! Downstream crates with custom signals can register them on a
//! [`SignalRegistry`] and call [`run_cli`] from a thin binary wrapper.

mod cli;
mod csv;
mod gas;
mod handler;
mod lookahead;
mod output;
mod profile;
mod records;
mod run;
mod spec;
mod summary;

pub(crate) use spec::{
    FeeBpsSpec, build_order_rules, resolve_fees_for_instruments, validate_order_size_inputs,
};

use anyhow::Result;
use cli::CliArgs;
use monte_core::InstrumentId;
use monte_core::build_info::{ExtensionBuildInfo, startup_line_with_extension};
use monte_signals::SignalRegistry;
use run::run_simulation;
use spec::SimulationSpec;

pub(crate) fn warn_missing_latencies(
    instrument: &InstrumentId,
    submit: Option<u64>,
    cancel: Option<u64>,
    fallback_ms: u64,
) {
    let missing = match (submit, cancel) {
        (None, None) => "submit_latency_to_md_ms, cancel_latency_to_md_ms",
        (None, _) => "submit_latency_to_md_ms",
        (_, None) => "cancel_latency_to_md_ms",
        _ => return,
    };
    eprintln!(
        "warning: {instrument}: defaulting {missing} to {fallback_ms} ms. Set measured latencies or pass {fallback_ms} explicitly."
    );
}

/// Run the `strategy_simulation` CLI using the provided [`SignalRegistry`].
///
/// Strategy configs are validated against `registry.validation_registry()`, so
/// any custom signal types registered on `registry` are accepted alongside the
/// built-in signals.
pub fn run_cli(args: impl IntoIterator<Item = String>, registry: &SignalRegistry) -> Result<()> {
    run_cli_inner(args, registry, None)
}

/// Run the `strategy_simulation` CLI with downstream extension build metadata,
/// included in the startup version line logged to stderr.
pub fn run_cli_with_extension(
    args: impl IntoIterator<Item = String>,
    registry: &SignalRegistry,
    extension: ExtensionBuildInfo<'_>,
) -> Result<()> {
    run_cli_inner(args, registry, Some(extension))
}

fn run_cli_inner(
    args: impl IntoIterator<Item = String>,
    registry: &SignalRegistry,
    extension: Option<ExtensionBuildInfo<'_>>,
) -> Result<()> {
    let args = CliArgs::parse(args)?;
    #[cfg(not(feature = "profiling"))]
    if args.profile {
        anyhow::bail!("--profile requires building strategy_simulation with --features profiling");
    }
    eprintln!(
        "{}",
        startup_line_with_extension("strategy_simulation", env!("MONTE_GIT_COMMIT"), extension)
    );
    let validation = registry.validation_registry();
    let spec = SimulationSpec::from_path_with_registry(&args.config_path, &validation)?;
    let summary = run_simulation(spec, args.profile, registry)?;
    println!("{}", serde_json::to_string(&summary)?);
    Ok(())
}
