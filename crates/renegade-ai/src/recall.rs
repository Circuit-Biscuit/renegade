//! Search by meaning (docs/specs/tabs-and-omnibox.md, With AI: semantic recall; D82): the
//! history's pages as vectors of one embedding model, and the ones nearest what was typed.

use std::collections::HashMap;

/// The pages' vectors, normalised, by address.
#[derive(Default)]
pub struct Index {
    pub model: String,
    vectors: HashMap<String, Vec<f32>>,
}

/// Below this, a page is not "about" what was typed.
// ponytail: one threshold for every model; a per-model one in the `models` pack if a model's
// scores run higher or lower than this suits.
pub const MIN_SIMILARITY: f32 = 0.5;

/// A page this alike a topic's pages, on average, is about that topic (tab triage).
// ponytail: one threshold for every model, like MIN_SIMILARITY; per model in the pack if needed.
pub const TOPIC_SIMILARITY: f32 = 0.7;

fn normalised(mut vector: Vec<f32>) -> Option<Vec<f32>> {
    let length = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !length.is_normal() {
        return None;
    }
    vector.iter_mut().for_each(|v| *v /= length);
    Some(vector)
}

impl Index {
    pub fn new(model: &str, vectors: impl IntoIterator<Item = (String, Vec<f32>)>) -> Self {
        let mut index = Self {
            model: model.to_owned(),
            vectors: HashMap::new(),
        };
        for (url, vector) in vectors {
            index.insert(url, vector);
        }
        index
    }

    /// Keeps `vector` for `url`; a zero vector is not kept.
    pub fn insert(&mut self, url: String, vector: Vec<f32>) {
        if let Some(vector) = normalised(vector) {
            self.vectors.insert(url, vector);
        }
    }

    /// Forgets `url`'s vector.
    pub fn remove(&mut self, url: &str) {
        self.vectors.remove(url);
    }

    pub fn has(&self, url: &str) -> bool {
        self.vectors.contains_key(url)
    }

    pub fn len(&self) -> usize {
        self.vectors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.vectors.is_empty()
    }

    /// The topic of each of `urls`, by number: each page joins the first topic whose pages'
    /// mean it is [`TOPIC_SIMILARITY`] alike, else starts one. `None` for a page without a
    /// vector (or with another model's).
    // ponytail: one greedy pass, so the order of `urls` can matter at the edges; fine for tens
    // of tabs, a proper clustering if topics come out wrong.
    pub fn topics(&self, urls: &[&str]) -> Vec<Option<usize>> {
        let mut sums: Vec<Vec<f32>> = Vec::new();
        let length = self.vectors.values().map(Vec::len).max().unwrap_or(0);
        (urls.iter())
            .map(|url| {
                let vector = self.vectors.get(*url).filter(|v| v.len() == length)?;
                let alike = |sum: &Vec<f32>| {
                    let norm = sum.iter().map(|v| v * v).sum::<f32>().sqrt();
                    sum.iter().zip(vector).map(|(a, b)| a * b).sum::<f32>() / norm
                };
                let topic = match sums.iter().position(|sum| alike(sum) >= TOPIC_SIMILARITY) {
                    Some(topic) => topic,
                    None => {
                        sums.push(vec![0.0; length]);
                        sums.len() - 1
                    }
                };
                sums[topic]
                    .iter_mut()
                    .zip(vector)
                    .for_each(|(s, v)| *s += v);
                Some(topic)
            })
            .collect()
    }

    /// The `limit` pages nearest `query`, most similar first, none under [`MIN_SIMILARITY`].
    /// Vectors of another length (another model's) never match.
    // ponytail: a scan of every page, about a millisecond for 10,000 pages of 768 numbers; an
    // approximate index if histories grow past that.
    pub fn nearest(&self, query: Vec<f32>, limit: usize) -> Vec<(&str, f32)> {
        let Some(query) = normalised(query) else {
            return Vec::new();
        };
        let mut found: Vec<(&str, f32)> = (self.vectors.iter())
            .filter(|(_, v)| v.len() == query.len())
            .map(|(url, v)| (url.as_str(), v.iter().zip(&query).map(|(a, b)| a * b).sum()))
            .filter(|(_, score)| *score >= MIN_SIMILARITY)
            .collect();
        found.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
        found.truncate(limit);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_pages_come_first_and_unrelated_ones_not_at_all() {
        let index = Index::new(
            "m",
            [
                ("https://a.example/delta".to_owned(), vec![1.0, 0.1, 0.0]),
                ("https://b.example/zstd".to_owned(), vec![0.8, 0.5, 0.0]),
                ("https://c.example/cats".to_owned(), vec![0.0, 0.0, 1.0]),
                ("https://d.example/zero".to_owned(), vec![0.0, 0.0, 0.0]),
            ],
        );
        assert_eq!(index.len(), 3);
        let found: Vec<&str> = index
            .nearest(vec![2.0, 0.0, 0.0], 5)
            .into_iter()
            .map(|f| f.0)
            .collect();
        assert_eq!(found, ["https://a.example/delta", "https://b.example/zstd"]);
        assert_eq!(index.nearest(vec![1.0, 0.0, 0.0], 1).len(), 1);
        // Another model's length, or nothing typed that means anything.
        assert!(index.nearest(vec![1.0, 0.0], 5).is_empty());
        assert!(index.nearest(vec![0.0, 0.0, 0.0], 5).is_empty());
    }

    #[test]
    fn alike_pages_share_a_topic() {
        let index = Index::new(
            "m",
            [
                ("gpu1".to_owned(), vec![1.0, 0.1, 0.0]),
                ("cat".to_owned(), vec![0.0, 0.0, 1.0]),
                ("gpu2".to_owned(), vec![0.9, 0.3, 0.0]),
                ("gpu3".to_owned(), vec![0.95, 0.0, 0.1]),
            ],
        );
        let urls = ["gpu1", "cat", "unknown", "gpu2", "gpu3"];
        assert_eq!(
            index.topics(&urls),
            [Some(0), Some(1), None, Some(0), Some(0)]
        );
    }
}
