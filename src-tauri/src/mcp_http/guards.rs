//! HTTP caller provenance and route guards.

use axum::{
    Json,
    extract::{ConnectInfo, FromRequestParts, OptionalFromRequestParts},
    http::{StatusCode, request::Parts},
};
use std::{convert::Infallible, future, net::SocketAddr};

type Refusal = (StatusCode, Json<serde_json::Value>);

/// The connection address and what the credential middleware verified.
/// Transport admission alone does not make a caller a verified owner.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CallerAuthority {
    addr: SocketAddr,
    verified: bool,
    direct_mcp: bool,
}

impl CallerAuthority {
    pub(super) const LOCAL: Self = Self {
        addr: SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 0),
        verified: false,
        direct_mcp: false,
    };

    pub(super) fn verified(addr: SocketAddr) -> Self {
        Self {
            addr,
            verified: true,
            ..Self::LOCAL
        }
    }

    pub(super) fn allows_direct_acp_interrupt(self) -> bool {
        self.direct_mcp && self.is_owner() && self.addr.ip().is_loopback()
    }

    fn from_parts(parts: &Parts, addr: SocketAddr) -> Self {
        Self {
            addr,
            ..parts
                .extensions
                .get::<Self>()
                .copied()
                .unwrap_or(Self::LOCAL)
        }
    }

    pub(crate) fn addr(self) -> SocketAddr {
        self.addr
    }

    pub(super) fn credentials_verified(self) -> bool {
        self.verified
    }

    pub(crate) fn is_owner(self) -> bool {
        self.verified || self.addr.ip().is_loopback()
    }

    pub(super) fn require_owner(self) -> Result<(), Refusal> {
        self.is_owner()
            .then_some(())
            .ok_or_else(|| refusal("This endpoint requires loopback access or authentication"))
    }

    pub(super) fn require_loopback(self) -> Result<(), Refusal> {
        if self.addr.ip().is_loopback() {
            Ok(())
        } else {
            Err(refusal("This endpoint is only accessible from localhost"))
        }
    }
}

fn refusal(message: &str) -> Refusal {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({"error": message})),
    )
}

impl<S: Send + Sync> FromRequestParts<S> for CallerAuthority {
    type Rejection = <ConnectInfo<SocketAddr> as FromRequestParts<S>>::Rejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let ConnectInfo(addr) =
            <ConnectInfo<SocketAddr> as FromRequestParts<S>>::from_request_parts(parts, state)
                .await?;
        Ok(Self {
            direct_mcp: true,
            ..Self::from_parts(parts, addr)
        })
    }
}

/// Only the story and workflow adapters historically default a missing address to loopback.
impl<S: Send + Sync> OptionalFromRequestParts<S> for CallerAuthority {
    type Rejection = Infallible;

    fn from_request_parts(
        parts: &mut Parts,
        _: &S,
    ) -> impl Future<Output = Result<Option<Self>, Self::Rejection>> {
        let addr = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|info| info.0);
        future::ready(Ok(addr
            .or_else(|| parts.extensions.get::<Self>().map(|_| Self::LOCAL.addr))
            .map(|addr| Self::from_parts(parts, addr))))
    }
}

impl From<SocketAddr> for CallerAuthority {
    fn from(addr: SocketAddr) -> Self {
        Self {
            addr,
            ..Self::LOCAL
        }
    }
}

impl From<CallerAuthority> for crate::launch_service::Authority {
    fn from(caller: CallerAuthority) -> Self {
        Self::Caller {
            owner: caller.is_owner(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_ipv4_loopback() {
        let addr: SocketAddr = "127.0.0.1:42".parse().unwrap();
        assert!(CallerAuthority::from(addr).require_owner().is_ok());
    }

    #[test]
    fn accepts_ipv6_loopback() {
        let addr: SocketAddr = "[::1]:42".parse().unwrap();
        assert!(CallerAuthority::from(addr).require_owner().is_ok());
    }

    #[test]
    fn accepts_authenticated_remote() {
        let addr: SocketAddr = "100.64.1.42:443".parse().unwrap();
        assert!(CallerAuthority::verified(addr).require_owner().is_ok());
    }

    #[test]
    fn rejects_unauthenticated_lan() {
        let addr: SocketAddr = "192.168.1.42:80".parse().unwrap();
        let err = CallerAuthority::from(addr)
            .require_owner()
            .expect_err("unauthenticated LAN must be rejected");
        assert_eq!(err.0, StatusCode::FORBIDDEN);
    }

    #[test]
    fn rejects_unauthenticated_public() {
        let addr: SocketAddr = "8.8.8.8:80".parse().unwrap();
        assert!(CallerAuthority::from(addr).require_owner().is_err());
    }

    #[test]
    fn accepts_authenticated_public() {
        let addr: SocketAddr = "8.8.8.8:80".parse().unwrap();
        assert!(CallerAuthority::verified(addr).require_owner().is_ok());
    }

    #[test]
    fn localhost_only_accepts_loopback() {
        let v4: SocketAddr = "127.0.0.1:42".parse().unwrap();
        let v6: SocketAddr = "[::1]:42".parse().unwrap();
        assert!(CallerAuthority::from(v4).require_loopback().is_ok());
        assert!(CallerAuthority::from(v6).require_loopback().is_ok());
    }

    #[test]
    fn localhost_only_rejects_remote_even_authenticated() {
        // localhost_only ignores auth entirely — it is the strict RCE gate.
        let lan: SocketAddr = "192.168.1.42:80".parse().unwrap();
        let public: SocketAddr = "8.8.8.8:80".parse().unwrap();
        assert_eq!(
            CallerAuthority::from(lan)
                .require_loopback()
                .expect_err("LAN must be rejected")
                .0,
            StatusCode::FORBIDDEN
        );
        assert!(CallerAuthority::from(public).require_loopback().is_err());
    }
}
