use crate::storage::config::EmbedProvider;

pub trait EmbeddingProvider: Send + Sync {
    fn name(&self) -> &'static str;
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String>;
}

pub fn provider_for(kind: EmbedProvider) -> Option<Box<dyn EmbeddingProvider>> {
    match kind {
        EmbedProvider::None => None,
        EmbedProvider::Local => Some(Box::new(UnconfiguredProvider {
            name: "local-onnx",
        })),
        EmbedProvider::Cloud => Some(Box::new(UnconfiguredProvider {
            name: "cloud",
        })),
    }
}

struct UnconfiguredProvider {
    name: &'static str,
}

impl EmbeddingProvider for UnconfiguredProvider {
    fn name(&self) -> &'static str {
        self.name
    }

    fn embed(&self, _texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        Err(format!("{} provider not configured", self.name))
    }
}
