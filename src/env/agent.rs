//! The environments agents may use (plan agent-protection §5.3, E3).
//!
//! The ACP service reaches the environment of every agent, every agent's command, and every
//! file an agent reads through [`AgentEnvs`], which resolves an [`AgentHost`] and checks again
//! that what it got is not the local machine. The application builds it from its registry, so
//! that the service never names a general resolver.

use std::sync::Arc;

use contracts::requires;

use super::{EnvHandle, EnvResolver};
use crate::core::agent::placement::AgentHost;
use crate::core::violation;

/// The contract's message, shared by the helper and the checks in the bodies.
const NEVER_LOCAL: &str = "an agent's environment is never the local one";

/// The environments agents may use: resolves an [`AgentHost`], never the local machine.
///
/// # Examples
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use std::sync::Arc;
///
/// use guru::core::agent::placement::AgentHost;
/// use guru::env::{AgentEnvs, EnvHandle, EnvId, EnvResolver};
///
/// #[derive(Debug)]
/// struct NoEnvironments;
/// impl EnvResolver for NoEnvironments {
///     fn resolve(&self, _: EnvId) -> Option<EnvHandle> {
///         None
///     }
/// }
///
/// let envs = AgentEnvs::new(Arc::new(NoEnvironments));
/// let host = AgentHost::try_from("ssh://build-01".parse::<EnvId>()?)?;
/// assert!(envs.resolve(&host).is_none());
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct AgentEnvs {
    resolver: Arc<dyn EnvResolver>,
}

impl AgentEnvs {
    /// Wraps the application's resolver.
    #[must_use]
    pub fn new(resolver: Arc<dyn EnvResolver>) -> Self {
        Self { resolver }
    }

    /// Returns the environment of `host`, if it exists.
    ///
    /// A resolver that gives the local machine for an agent's host is a bug below the core:
    /// it is caught here, logged, and answered with `None`, so that nothing starts there.
    ///
    /// # Panics
    ///
    /// Panics in debug and test builds if the resolver gives the local environment (contract
    /// violation).
    #[must_use]
    pub fn resolve(&self, host: &AgentHost) -> Option<EnvHandle> {
        let env = self.resolver.resolve(host.as_env_id().clone())?;
        check_agent_env(&env);
        if env.id().is_local() {
            violation::report("AgentEnvs::resolve", NEVER_LOCAL);
            return None;
        }
        Some(env)
    }
}

/// Checks that an agent's environment is not the local machine: the contract of
/// [`AgentEnvs::resolve`] and of the ACP service's spawn of an agent (E3, E5). Callers repeat
/// the check in their bodies, for release builds.
///
/// # Panics
///
/// Panics in debug and test builds if `env` is the local environment (contract violation).
#[requires(!env.id().is_local(), "an agent's environment is never the local one")]
pub(crate) fn check_agent_env(env: &EnvHandle) {
    let _ = env;
}

/// Reports an agent's environment that is the local machine, found by a caller's own check
/// after [`check_agent_env`], and returns `true` if it was.
pub(crate) fn caught_local(function: &'static str, env: &EnvHandle) -> bool {
    let local = env.id().is_local();
    if local {
        violation::report(function, NEVER_LOCAL);
    }
    local
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::location::EnvId;
    use crate::testing::MemoryEnv;

    /// A resolver with a bug: it gives the same environment for every id.
    #[derive(Debug)]
    struct Always(EnvHandle);

    impl EnvResolver for Always {
        fn resolve(&self, _: EnvId) -> Option<EnvHandle> {
            Some(self.0.clone())
        }
    }

    fn host(name: &str) -> AgentHost {
        AgentHost::try_from(name.parse::<EnvId>().expect("an id")).expect("an agent host")
    }

    #[test]
    fn a_remote_environment_is_resolved() {
        let id: EnvId = "container://test".parse().expect("an id");
        let env = EnvHandle::new(Arc::new(MemoryEnv::with_id(id.clone())));
        let envs = AgentEnvs::new(Arc::new(Always(env)));
        let resolved = envs.resolve(&host("container://test")).expect("resolved");
        assert_eq!(resolved.id(), id);
    }

    #[test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "contracts are checked only with debug assertions"
    )]
    #[should_panic(expected = "an agent's environment is never the local one")]
    fn a_resolver_that_gives_the_local_environment_panics_in_debug_builds() {
        let envs = AgentEnvs::new(Arc::new(Always(EnvHandle::new(Arc::new(MemoryEnv::new())))));
        let _ = envs.resolve(&host("ssh://build-01"));
    }

    #[test]
    fn the_callers_check_reports_the_local_environment() {
        let local = EnvHandle::new(Arc::new(MemoryEnv::new()));
        assert!(caught_local("test", &local));
        let id: EnvId = "ssh://build-01".parse().expect("an id");
        let remote = EnvHandle::new(Arc::new(MemoryEnv::with_id(id)));
        assert!(!caught_local("test", &remote));
    }
}
