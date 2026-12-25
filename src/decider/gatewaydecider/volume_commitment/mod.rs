pub mod clock;
pub mod controller;
pub mod dsl;
pub mod inputs;
pub mod nudge;
pub mod plan;
pub mod scheduler;
pub mod server;
pub mod state;
pub mod test_cycle_log;
pub mod volume;

use std::sync::Arc;

use once_cell::sync::OnceCell;

use crate::config::{ClickHouseAnalyticsConfig, VolumeCommitmentConfig};
use crate::logger;

pub use dsl::DslInputSource;
pub use inputs::{Commitment, CommitmentInputs, MeasuredVolume};
pub use nudge::{NudgeOutcome, VolumeSteerInfo, VolumeSteerOutcome};
pub use plan::{DroppedPsp, PspPlan, SteeringPlan};
pub use state::RedisStateStore;
pub use volume::{VolumeError, VolumeReader, STEERED_APPROACH};

pub const FEATURE_FLAG: &str = "volume_commitment_routing_enabled";

pub struct Deps {
    pub config: VolumeCommitmentConfig,
    pub inputs: DslInputSource,
    pub state: RedisStateStore,
    pub volume: VolumeReader,
}

static DEPS: OnceCell<Arc<Deps>> = OnceCell::new();

impl Deps {
    pub async fn build(
        config: &VolumeCommitmentConfig,
        clickhouse: &ClickHouseAnalyticsConfig,
    ) -> Self {
        let volume = if clickhouse.enabled {
            logger::info!(
                tag = "volume_commitment",
                "measuring delivered volume from clickhouse"
            );
            VolumeReader::new(clickhouse)
        } else {
            logger::warn!(
                tag = "volume_commitment",
                "clickhouse analytics is disabled; no delivered volume can be measured, so no \
                 commitment will be paced"
            );
            VolumeReader::unavailable()
        };

        Self {
            config: config.clone(),
            inputs: DslInputSource {
                test_day_secs: config.test_day_secs(),
            },
            state: RedisStateStore,
            volume,
        }
    }

    pub fn install(deps: Arc<Self>) {
        let _ = DEPS.set(deps);
    }

    pub fn get() -> Option<&'static Arc<Self>> {
        DEPS.get()
    }
}
