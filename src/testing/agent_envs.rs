//! Agents' environments for tests (plan agent-protection P1).
//!
//! Agents never run in the local environment, so tests run them in a remote environment that
//! a [`MemoryEnv`](super::MemoryEnv) stands for, made with `MemoryEnv::with_id`.

use std::sync::Arc;

use crate::core::agent::placement::{ContainerFacts, HostFacts, Isolation, Probe, SshFacts};
use crate::core::location::EnvId;
use crate::env::{AgentEnvs, EnvHandle, EnvResolver};

/// The container that tests run agents in, as a location name's environment.
pub const TEST_AGENT_ENV: &str = "container://test";

/// The id the tests' containers report: 64 hex digits, as the engines write them.
pub const TEST_CONTAINER_ID: &str =
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// The facts a host of `env`'s kind reports when an agent may run there without a question,
/// for `MemoryEnv::set_host_facts`: a devcontainer whose isolation is not weakened, with the
/// id [`TEST_CONTAINER_ID`], or an SSH host that shares nothing with this machine. `None` for
/// the local environment, which no facts make a place for agents.
#[must_use]
pub fn safe_host_facts(env: &EnvId) -> Option<HostFacts> {
    match env {
        EnvId::Local => None,
        EnvId::Container(name) => Some(HostFacts::Container(ContainerFacts {
            id: TEST_CONTAINER_ID.to_owned(),
            name: name.clone(),
            devcontainer: true,
            project: None,
            isolation: Isolation::default(),
            mounts: Vec::new(),
        })),
        EnvId::Ssh(host) => Some(HostFacts::Ssh(SshFacts {
            host: host.clone(),
            control_dir: Probe::NotMatched,
            home: Some(Probe::NotMatched),
            state_dir: Probe::NotMatched,
            config_dir: Some(Probe::NotMatched),
        })),
    }
}

/// Resolves an id to the environment among its own that has that id, as the application's
/// registry does.
#[derive(Debug)]
struct ById(Vec<EnvHandle>);

impl EnvResolver for ById {
    fn resolve(&self, id: EnvId) -> Option<EnvHandle> {
        self.0.iter().find(|env| env.id() == id).cloned()
    }
}

/// Agents' environments that resolve each host to the environment of the same id in `envs`.
#[must_use]
pub fn agent_envs(envs: impl IntoIterator<Item = EnvHandle>) -> AgentEnvs {
    AgentEnvs::new(Arc::new(ById(envs.into_iter().collect())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::agent::placement::AgentHost;
    use crate::testing::MemoryEnv;

    #[test]
    fn hosts_resolve_to_the_environment_of_their_id() {
        let id: EnvId = TEST_AGENT_ENV.parse().expect("an id");
        let other: EnvId = "ssh://elsewhere".parse().expect("an id");
        let envs = agent_envs([EnvHandle::new(Arc::new(MemoryEnv::with_id(id.clone())))]);
        let host = AgentHost::try_from(id.clone()).expect("a host");
        assert_eq!(envs.resolve(&host).map(|e| e.id()), Some(id));
        let host = AgentHost::try_from(other).expect("a host");
        assert!(envs.resolve(&host).is_none());
    }

    #[test]
    fn safe_facts_are_of_the_environment_s_kind() {
        for id in [TEST_AGENT_ENV, "ssh://host"] {
            let id: EnvId = id.parse().expect("an id");
            assert!(safe_host_facts(&id).is_some_and(|facts| facts.is_of(&id)));
        }
        assert_eq!(safe_host_facts(&EnvId::Local), None);
    }
}
