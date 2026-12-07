//! Application entry points for managed launch and session lifecycle.
//! Adapters authenticate callers; internal run owners use explicit authority.
pub(crate) mod managed;
pub(crate) mod session;
pub(crate) mod spawn;
pub(crate) mod transaction;
pub(crate) mod workspace;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Authority {
    Internal,
    Caller { owner: bool },
}
impl Authority {
    pub(crate) fn is_owner(self) -> bool {
        matches!(self, Self::Internal | Self::Caller { owner: true })
    }
}

#[cfg(test)]
impl From<std::net::SocketAddr> for Authority {
    fn from(addr: std::net::SocketAddr) -> Self {
        Self::Caller {
            owner: addr.ip().is_loopback(),
        }
    }
}

mod locks;
pub(crate) use locks::LaunchLocks;

pub(crate) mod description;
pub(crate) mod identity;
pub(crate) mod validation;
