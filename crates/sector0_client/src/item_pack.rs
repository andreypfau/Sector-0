//! Make Sector-0 items visible to the regular mcrs model baker.
use bevy::{
    asset::io::{
        AssetReaderError, AssetSourceBuilders, ErasedAssetReader, PathStream, Reader, VecReader,
        memory::{Dir, MemoryAssetReader},
    },
    prelude::App,
    tasks::{
        BoxedFuture,
        futures_lite::{StreamExt, stream},
    },
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

include!(concat!(env!("OUT_DIR"), "/pack.rs"));
const LABELS: &[u8] =
    include_bytes!("../../../client/src/main/resources/assets/sector0/lang/ru_ru.json");
struct Layer {
    base: Arc<dyn ErasedAssetReader>,
    items: MemoryAssetReader,
}
impl Layer {
    fn new(base: Arc<dyn ErasedAssetReader>) -> Self {
        let root = Dir::default();
        fill(&root);
        Self {
            base,
            items: MemoryAssetReader { root },
        }
    }
    fn reader(&self, path: &Path) -> &dyn ErasedAssetReader {
        if path.starts_with("sector0") {
            &self.items
        } else {
            self.base.as_ref()
        }
    }
}
impl ErasedAssetReader for Layer {
    fn read<'a>(
        &'a self,
        path: &'a Path,
    ) -> BoxedFuture<'a, Result<Box<dyn Reader + 'a>, AssetReaderError>> {
        if path != Path::new("minecraft/lang/en_us.json") {
            return self.reader(path).read(path);
        }
        Box::pin(async move {
            let mut reader = self.base.read(path).await?;
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).await?;
            // mcrs loads a single language table. Extend only Sector-0 keys.
            type Labels = serde_json::Map<String, serde_json::Value>;
            if let (Ok(mut map), Ok(extra)) = (
                serde_json::from_slice::<Labels>(&bytes),
                serde_json::from_slice::<Labels>(LABELS),
            ) {
                map.extend(extra.into_iter().filter(|(k, _)| k.contains(".sector0.")));
                if let Ok(merged) = serde_json::to_vec(&map) {
                    bytes = merged;
                }
            }
            Ok(Box::new(VecReader::new(bytes)) as Box<dyn Reader>)
        })
    }
    fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> BoxedFuture<'a, Result<Box<PathStream>, AssetReaderError>> {
        if !path.as_os_str().is_empty() {
            return self.reader(path).read_directory(path);
        }
        Box::pin(async move {
            let paths = self.base.read_directory(path).await?;
            let extra = stream::iter([PathBuf::from("sector0")]);
            Ok(Box::new(paths.chain(extra)) as Box<PathStream>)
        })
    }
    fn is_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> BoxedFuture<'a, Result<bool, AssetReaderError>> {
        self.reader(path).is_directory(path)
    }
    fn read_meta<'a>(
        &'a self,
        path: &'a Path,
    ) -> BoxedFuture<'a, Result<Box<dyn Reader + 'a>, AssetReaderError>> {
        self.reader(path).read_meta(path)
    }
    fn read_meta_bytes<'a>(
        &'a self,
        path: &'a Path,
    ) -> BoxedFuture<'a, Result<Vec<u8>, AssetReaderError>> {
        self.reader(path).read_meta_bytes(path)
    }
}
/// Register between vanilla::register and AssetPlugin. Keep the shared loading
/// directory, so the client jar may finish asynchronously as usual.
pub fn install(app: &mut App) {
    let mut builders = app.world_mut().resource_mut::<AssetSourceBuilders>();
    if let Some(source) = builders.get_mut("vanilla") {
        let base: Arc<dyn ErasedAssetReader> = Arc::from((source.reader)());
        source.reader = Box::new(move || Box::new(Layer::new(base.clone())));
    } else {
        tracing::error!("Sector-0 icons require the vanilla asset source");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::tasks::{block_on, futures_lite::StreamExt};
    #[test]
    fn inventory_reader_includes_all_namespaces_and_models() {
        let base = Dir::default();
        base.insert_asset(
            Path::new("minecraft/lang/en_us.json"),
            br#"{"item.minecraft.test":"Vanilla"}"#.to_vec(),
        );
        let pack = Layer::new(Arc::new(MemoryAssetReader { root: base }));
        block_on(async {
            let folders = pack
                .read_directory(Path::new(""))
                .await
                .unwrap()
                .collect::<Vec<_>>()
                .await;
            assert!(folders.contains(&PathBuf::from("minecraft")));
            assert!(folders.contains(&PathBuf::from("sector0")));
            assert!(IDS.len() >= 86);
            for id in IDS {
                for file in [
                    format!("items/{id}.json"),
                    format!("models/item/{id}.json"),
                    format!("textures/item/{id}.png"),
                ] {
                    let path = Path::new("sector0").join(file);
                    let mut reader = pack.read(&path).await.unwrap();
                    let mut bytes = Vec::new();
                    reader.read_to_end(&mut bytes).await.unwrap();
                    if path.extension().unwrap() == "png" {
                        assert!(image::load_from_memory(&bytes).is_ok(), "{id}");
                    } else {
                        assert!(
                            serde_json::from_slice::<serde_json::Value>(&bytes).is_ok(),
                            "{id}"
                        );
                    }
                }
            }
            let mut reader = pack
                .read(Path::new("minecraft/lang/en_us.json"))
                .await
                .unwrap();
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).await.unwrap();
            let lang: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(lang["item.minecraft.test"], "Vanilla");
            assert!(lang["item.sector0.tactical_radio"].is_string());
            assert!(crate::tactical::presentation::Device::for_id("tactical_radio").is_some());
        })
    }
}
