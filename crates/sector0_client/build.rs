//! Bundle the same authored pack used by the Java module. A missing resource is
//! a build error, not a purple missing-model cube after joining the server.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

fn main() -> io::Result<()> {
    let source = Path::new("../../client/src/main/resources/assets/sector0");
    let items = source.join("items");
    println!("cargo:rerun-if-changed={}", items.display());
    let mut ids = Vec::new();
    for file in fs::read_dir(&items)? {
        let path = file?.path();
        if path.extension().is_some_and(|x| x == "json") {
            if let Some(id) = path.file_stem().and_then(|x| x.to_str()) {
                ids.push(id.to_owned());
            }
        }
    }
    ids.sort();
    let mut code = format!("#[cfg(test)] const IDS:&[&str]=&{ids:?};\nfn fill(root:&Dir){{\n");
    let mut icons = String::from("pub(crate) const ICONS:&[(&str,&[u8])]=&[");
    for id in ids {
        for file in [
            format!("items/{id}.json"),
            format!("models/item/{id}.json"),
            format!("textures/item/{id}.png"),
        ] {
            let mut path = source.join(&file);
            if file.ends_with(".png") && path.is_file() {
                icons.push_str(&format!(r#"({id:?},include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"),"/../../client/src/main/resources/assets/sector0/{file}"))),"#));
            }
            if file.ends_with(".png") && !path.exists() {
                path = Path::new("../../assets/equipment")
                    .join(&id)
                    .join(format!("{id}.png"));
            }
            println!("cargo:rerun-if-changed={}", path.display());
            let _ = fs::metadata(&path)
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
            let path = format!("/{}", path.to_string_lossy().replace('\\', "/"));
            code.push_str(&format!("root.insert_asset(Path::new(\"sector0/{file}\"),include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"),{path:?})).as_slice());\n"));
        }
    }
    code.push_str("}\n");
    code.push_str(&icons);
    code.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR"))?)
            .join("pack.rs"),
        code,
    )
}
