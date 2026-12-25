// SPDX-License-Identifier: MIT OR Apache-2.0

//! README "An application that installs its own rustls provider first keeps it". This file is its own test binary
//! (its own process), so nothing else installs a provider before this one does.

use surfaceant_client::ExtraRoots;

#[cfg(feature = "aws-lc-rs")]
fn base() -> rustls::crypto::CryptoProvider {
    rustls::crypto::aws_lc_rs::default_provider()
}
#[cfg(all(feature = "ring", not(feature = "aws-lc-rs")))]
#[allow(deprecated)] // `ring` provider: see `ensure_tls_provider` in surfaceant-client
fn base() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

#[test]
fn a_provider_installed_first_is_the_one_in_use_afterwards() {
    let mut mine = base();
    mine.kx_groups.truncate(1); // distinguishable from the client's own default, which offers several groups
    assert!(
        base().kx_groups.len() > 1,
        "control: the stock provider offers more than one group"
    );
    mine.install_default().expect("first install wins");
    let ck = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).expect("cert");
    ExtraRoots::from_pem(ck.cert.pem().as_bytes()).expect("roots");
    let after = rustls::crypto::CryptoProvider::get_default().expect("installed");
    assert_eq!(
        after.kx_groups.len(),
        1,
        "the client did not replace the application's provider"
    );
}
