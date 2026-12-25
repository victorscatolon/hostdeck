//! Bodies of the last responses, in memory only.
use hostdeck_core::api::ApiResponse;
use hostdeck_core::{Error, Result};
use std::collections::VecDeque;
use std::sync::Arc;

/// Of all the bodies together. The last response always stays.
const TOTAL: usize = 256 << 20;
const COUNT: usize = 500;

pub struct Kept {
    pub response: ApiResponse,
    pub body: Vec<u8>,
    /// HTML of `pm.visualizer`.
    pub visualizer: Option<String>,
}

impl Kept {
    fn size(&self) -> usize {
        self.body.len()
            + self.visualizer.as_ref().map_or(0, String::len)
            + self.response.text.as_ref().map_or(0, String::len)
    }
}

/// From the least to the most recently used.
#[derive(Default)]
pub struct Responses(VecDeque<(String, Arc<Kept>)>);

impl Responses {
    pub fn add(&mut self, id: &str, kept: Kept) {
        self.add_limited(id, kept, TOTAL);
    }

    fn add_limited(&mut self, id: &str, kept: Kept, total: usize) {
        self.0.push_back((id.to_owned(), Arc::new(kept)));
        let mut size: usize = self.0.iter().map(|(_, k)| k.size()).sum();
        while self.0.len() > 1 && (size > total || self.0.len() > COUNT) {
            if let Some((_, old)) = self.0.pop_front() {
                size -= old.size();
            }
        }
    }

    pub fn get(&mut self, id: &str) -> Result<Arc<Kept>> {
        let at = self.0.iter().position(|(i, _)| i == id);
        let entry = at.and_then(|at| self.0.remove(at)).ok_or_else(|| {
            Error::not_found("the content of the response is no longer in memory")
                .with_detail("responseGone")
        })?;
        let kept = entry.1.clone();
        self.0.push_back(entry);
        Ok(kept)
    }

    pub fn close(&mut self, id: &str) {
        self.0.retain(|(i, _)| i != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_least_used_goes_first() {
        let kept = |size: usize| Kept {
            response: ApiResponse::default(),
            body: vec![0; size],
            visualizer: None,
        };
        let mut all = Responses::default();
        all.add_limited("a", kept(40), 100);
        all.add_limited("b", kept(40), 100);
        all.get("a").unwrap();
        all.add_limited("c", kept(40), 100);
        assert!(all.get("b").is_err());
        assert!(all.get("a").is_ok());
        all.add_limited("big", kept(500), 100);
        assert_eq!(all.0.len(), 1);
        all.close("big");
        assert!(all.get("big").is_err());
    }
}
