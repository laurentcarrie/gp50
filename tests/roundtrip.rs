use gp50::patch::Patch;
use gp50::protocol::{BODY_LEN, NAME_LEN};

fn fixture(data: &[u8]) -> [u8; BODY_LEN] {
    data.try_into().unwrap()
}

fn neo_soul() -> Patch {
    let mut name = [0; NAME_LEN];
    name[..8].copy_from_slice(b"Neo Soul");
    Patch::decode(1, &name, &fixture(include_bytes!("fixtures/01.bin"))).unwrap()
}

#[test]
fn yaml_round_trip_is_lossless() {
    for data in [
        &include_bytes!("fixtures/01.bin")[..],
        include_bytes!("fixtures/39.bin"),
    ] {
        let body = fixture(data);
        let mut name = [0; NAME_LEN];
        name[..10].fill(b'x');
        let yaml = serde_yaml_ng::to_string(&Patch::decode(7, &name, &body).unwrap()).unwrap();
        let patch: Patch = serde_yaml_ng::from_str(&yaml).unwrap();
        assert_eq!(patch.encode().unwrap(), (name, body));
    }
}

#[test]
fn footswitches_are_decoded() {
    let patch = neo_soul();
    let fs = |label: &str| {
        patch
            .modules
            .iter()
            .find(|m| m.module == label)
            .unwrap()
            .fs
            .clone()
    };
    assert_eq!(fs("DST").as_u64(), Some(1));
    assert_eq!(fs("DLY").as_u64(), Some(2));
    assert_eq!(fs("RVB").as_u64(), Some(2));
    assert_eq!(fs("AMP").as_str(), Some("off"));
}

#[test]
fn edits_are_applied() {
    let mut patch = neo_soul();
    patch.nom = "Test".into();
    patch.volume = 42;
    patch.modules.swap(1, 2);
    let dly = patch
        .modules
        .iter_mut()
        .find(|m| m.module == "DLY")
        .unwrap();
    dly.etat = "on".into();
    dly.fs = 1.into();
    let (name, body) = patch.encode().unwrap();
    let again = Patch::decode(1, &name, &body).unwrap();
    assert_eq!((again.nom.as_str(), again.volume), ("Test", 42));
    assert_eq!(again.modules[1].module, patch.modules[1].module);
    let dly = again.modules.iter().find(|m| m.module == "DLY").unwrap();
    assert_eq!((dly.etat.as_str(), dly.fs.as_u64()), ("on", Some(1)));
}

#[test]
fn invalid_files_are_rejected() {
    let mut patch = neo_soul();
    patch.modules[0].effet = "n'existe pas".into();
    assert!(patch.encode().is_err());
    let mut patch = neo_soul();
    patch.modules[0].fs = 3.into();
    assert!(patch.encode().is_err());
    let mut patch = neo_soul();
    patch.nom = "un nom beaucoup trop long".into();
    assert!(patch.encode().is_err());
}
