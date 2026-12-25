// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which TLS crypto provider the client installs, per feature. This file is its own test binary (its own process) so
//! no other test can have installed a provider first. The providers differ observably: only `aws-lc-rs` offers the
//! post-quantum `X25519MLKEM768` key exchange, so each case asserts it is present or absent, and the wrong provider
//! fails the case.

use rustls::NamedGroup;
use surfaceant_client::ExtraRoots;

fn installed_groups() -> Vec<NamedGroup> {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("cert");
    ExtraRoots::from_pem(ck.cert.pem().as_bytes())
        .expect("roots build, which installs the provider");
    rustls::crypto::CryptoProvider::get_default()
        .expect("a provider is installed")
        .kx_groups
        .iter()
        .map(|g| g.name())
        .collect()
}

#[cfg(feature = "aws-lc-rs")]
#[test]
fn aws_lc_rs_feature_installs_aws_lc_rs() {
    assert!(
        installed_groups().contains(&NamedGroup::X25519MLKEM768),
        "the aws-lc-rs provider offers X25519MLKEM768"
    );
}

#[cfg(all(feature = "ring", not(feature = "aws-lc-rs")))]
#[test]
fn default_installs_ring() {
    let groups = installed_groups();
    assert!(
        !groups.contains(&NamedGroup::X25519MLKEM768),
        "ring has no post-quantum group"
    );
    assert!(groups.contains(&NamedGroup::X25519), "ring offers X25519");
}
