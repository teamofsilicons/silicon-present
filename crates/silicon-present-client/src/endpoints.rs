//! Every teamofsilicons.com address Present's Rust code uses, and the settings that change each one. Nothing else in
//! the Rust code spells one out (docs and tests aside); the website has its own `web/lib/endpoints.ts`.
//!
//! `<app>.teamofsilicons.com` is an app's pages and `backend.<app>.teamofsilicons.com` is its backend, so an address
//! alone says which of the two a request goes to.
//!
//! An address is settled in this order: command-line flag, environment variable, saved setting, the address here.

use url::Url;

/// One address and the setting that changes it.
#[derive(Clone, Copy, Debug)]
pub struct Endpoint {
    /// The environment variable, the same in every app.
    pub name: &'static str,
    /// Team of Silicons' own address.
    pub address: &'static str,
}

const fn endpoint(name: &'static str, address: &'static str) -> Endpoint {
    Endpoint { name, address }
}

/// Present's backend: this API.
pub const PRESENT_BACKEND: Endpoint = endpoint("SILICON_PRESENT_BACKEND_URL", "https://backend.present.teamofsilicons.com");
/// Present's pages, for links people open.
pub const PRESENT: Endpoint = endpoint("SILICON_PRESENT_URL", "https://present.teamofsilicons.com");
/// The Silicon Accounts backend: sign-ins, keys and lookups.
pub const ACCOUNTS_BACKEND: Endpoint = endpoint("SILICON_ACCOUNTS_BACKEND_URL", "https://backend.accounts.teamofsilicons.com");
/// The Silicon Contacts backend.
pub const CONTACTS_BACKEND: Endpoint = endpoint("SILICON_CONTACTS_BACKEND_URL", "https://backend.contacts.teamofsilicons.com");
/// The Silicon Organizations backend.
pub const ORGANIZATIONS_BACKEND: Endpoint = endpoint("SILICON_ORGANIZATIONS_BACKEND_URL", "https://backend.organizations.teamofsilicons.com");
/// The Silicon Ting backend. The service sends tings only when it is set.
pub const TING_BACKEND: Endpoint = endpoint("SILICON_TING_BACKEND_URL", "https://backend.ting.teamofsilicons.com");
/// Iris, whose default profile photos browsers load.
pub const IRIS: Endpoint = endpoint("SILICON_IRIS_URL", "https://iris.teamofsilicons.com");

/// The issuer (`iss`) in every token from Team of Silicons' Accounts. It is a name, never an address to call.
pub const ACCOUNTS_ISSUER: &str = "https://accounts.teamofsilicons.com";

impl Endpoint {
    /// The address the settings give, if they give one.
    pub fn from_settings(&self, get: impl Fn(&str) -> Option<String>) -> Option<String> {
        let value = get(self.name)?.trim().trim_end_matches('/').to_owned();
        (!value.is_empty()).then_some(value)
    }

    /// The address to use: from the settings, else [`Endpoint::address`].
    pub fn resolve(&self, get: impl Fn(&str) -> Option<String>) -> String {
        self.from_settings(get).unwrap_or_else(|| self.address.to_owned())
    }
}

/// An address that sign-ins may be sent to: https, or plain http on this machine only, with no credentials, query or
/// fragment in it.
pub fn usable(raw: &str) -> Option<Url> {
    let url = Url::parse(raw.trim()).ok()?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    let safe = url.scheme() == "https" || (url.scheme() == "http" && local);
    (safe && url.username().is_empty() && url.password().is_none() && url.query().is_none() && url.fragment().is_none()).then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_replaces_the_address_unless_it_is_empty() {
        assert_eq!(PRESENT_BACKEND.resolve(|_| None), PRESENT_BACKEND.address);
        assert_eq!(PRESENT_BACKEND.resolve(|_| Some("  ".into())), PRESENT_BACKEND.address);
        assert_eq!(PRESENT_BACKEND.resolve(|name| (name == "SILICON_PRESENT_BACKEND_URL").then(|| "http://127.0.0.1:1/".into())), "http://127.0.0.1:1");
    }

    #[test]
    fn sign_ins_only_go_to_https_or_this_machine() {
        for good in ["https://accounts.example.com", "http://localhost:9740", "http://127.0.0.1:9741/", "http://[::1]:9741"] {
            assert!(usable(good).is_some(), "{good}");
        }
        for bad in ["http://accounts.example.com", "http://localhost.example.com", "http://127.0.0.1.example.com", "ftp://localhost", "https://a:b@example.com",
            "https://example.com?x=1", "https://example.com#x", "accounts.example.com", ""] {
            assert!(usable(bad).is_none(), "{bad}");
        }
    }
}
