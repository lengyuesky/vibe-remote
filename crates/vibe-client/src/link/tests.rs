use super::*;
use base64::Engine;
use p256::{
    ecdsa::{Signature, SigningKey, signature::Signer},
    elliptic_curve::rand_core::OsRng,
};
use vibe_protocol::B64;

fn public(key: &SigningKey) -> String {
    B64.encode(key.verifying_key().to_encoded_point(false).as_bytes())
}

fn sign(key: &SigningKey, payload: &[u8]) -> String {
    let signature: Signature = key.sign(payload);
    B64.encode(signature.to_bytes())
}

fn config(root: &Path, site: Site) -> Config {
    let keys = vibe_crypto::identity().unwrap();
    let (secret, key) = keys.split_once('.').unwrap();
    Config {
        url: "http://127.0.0.1".into(),
        name: "test".into(),
        id: "host".into(),
        token: id(),
        secret: secret.into(),
        key: key.into(),
        site,
        roots: vec![root.into()],
        shell: false,
        programs: Default::default(),
    }
}

fn access(browser: &str, admin: bool) -> AccessGrant {
    AccessGrant {
        grant: Grant {
            browser: browser.into(),
            key: id(),
            signer: id(),
            expires: 0,
            signature: String::new(),
        },
        admin,
        issuer: String::new(),
    }
}

#[test]
fn first_sync_requires_valid_site_signature_and_durable_pin() -> Result<()> {
    let data = tempfile::tempdir()?;
    let dir = data.path();
    let mut cfg = config(dir, Site::Legacy(access("first", false).grant));
    let key = SigningKey::random(&mut OsRng);
    let mut sync = AccessSync::new();
    let payload = access_payload(&cfg.id, &cfg.key, &format!("{}:1", sync.challenge), &[])?;
    let signature = sign(&key, &payload);
    let first = |sync: &mut AccessSync, cfg: &mut Config, dir: &Path| {
        sync.accept(dir, cfg, public(&key), &signature, vec![])
    };
    assert!(first(&mut AccessSync::new(), &mut cfg, dir).is_err());
    assert!(first(&mut sync, &mut cfg, &dir.join("missing")).is_err());
    assert!(matches!(cfg.site, Site::Legacy(_)));
    assert!(!dir.join("client.json").exists());
    first(&mut sync, &mut cfg, dir)?;
    assert!(first(&mut sync, &mut cfg, dir).is_err());
    let mut saved = crate::read_config(&dir.join("client.json"))?;
    let other = SigningKey::random(&mut OsRng);
    let payload = access_payload(&cfg.id, &cfg.key, &format!("{}:2", sync.challenge), &[])?;
    assert!(
        sync.accept(
            dir,
            &mut saved,
            public(&other),
            &sign(&other, &payload),
            vec![]
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn member_requires_a_matching_browser_approval_or_local_record() -> Result<()> {
    let data = tempfile::tempdir()?;
    let dir = data.path();
    let admin = SigningKey::random(&mut OsRng);
    let mut member = access("member", false);
    let cfg = config(dir, Site::Legacy(member.grant.clone()));
    assert!(!trusted(dir, &cfg, &member));
    member.issuer = public(&admin);
    member.grant.signature = sign(&admin, member.grant.payload(&cfg.id, &cfg.key).as_bytes());
    assert!(trusted(dir, &cfg, &member));
    member.grant.key = id();
    assert!(!trusted(dir, &cfg, &member));
    member.grant.signature = "local".into();
    assert!(!trusted(dir, &cfg, &member));
    let path = dir.join(format!("trust-{}.json", digest(&member.grant.browser)));
    save_private(&path, &serde_json::to_vec(&member.grant)?)?;
    assert!(trusted(dir, &cfg, &member));
    member.grant.expires = 1;
    assert!(!trusted(dir, &cfg, &member));
    Ok(())
}

#[tokio::test]
async fn signed_admin_access_establishes_a_tunnel_until_revoked() -> Result<()> {
    let data = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let dir = data.path();
    let key = SigningKey::random(&mut OsRng);
    let mut cfg = config(root.path(), Site::Authority(public(&key)));
    let sync = AccessSync::new();
    let challenge = sync.challenge.clone();
    let host_key = cfg.key.clone();
    let signed = |seq: u64, grants: Vec<AccessGrant>| -> Result<Wire> {
        let payload = access_payload("host", &host_key, &format!("{challenge}:{seq}"), &grants)?;
        Ok(Wire::Sync {
            grants,
            authority: public(&key),
            signature: sign(&key, &payload),
        })
    };
    let rt = Runtime::new(dir, &cfg, crate::runtime::Updates::Unmanaged)?;
    let (wire, _frames) = mpsc::channel(16);
    let (responses, _replies) = mpsc::channel(16);
    let mut router = Router {
        dir,
        cfg: &mut cfg,
        sync,
        mode: Mode::Cli,
        rt,
        wire,
        responses,
        peers: HashMap::new(),
        grants: HashMap::new(),
    };
    let keys = vibe_crypto::identity().unwrap();
    let (secret, public_key) = keys.split_once('.').unwrap();
    let mut phone = access("phone", true);
    phone.grant.key = public_key.into();
    let grants = vec![phone, access("desktop", true)];
    router.receive(signed(1, grants.clone())?).await?;
    let mut browser = Tunnel::new(secret, &host_key, "vibe-v1|phone.first|host", true).unwrap();
    router
        .receive(Wire::Frame {
            host: "host".into(),
            peer: "phone.first".into(),
            hello: true,
            data: browser.step("").unwrap(),
        })
        .await?;
    assert!(router.peers["phone.first"].access.admin);
    router.receive(signed(2, grants.clone())?).await?;
    assert!(router.peers.contains_key("phone.first"));
    router.receive(signed(3, vec![grants[1].clone()])?).await?;
    assert!(router.peers.is_empty());
    assert!(router.grants["desktop"].admin);
    Ok(())
}
