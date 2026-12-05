use fuzzy_matcher::FuzzyMatcher as _;
use fuzzy_matcher::skim::SkimMatcherV2;

/// One searchable row. `prefix` and `description` are stored lowercase once.
#[derive(Debug, Clone)]
pub struct Entry {
    pub prefix: String,
    pub description: String,
}

impl Entry {
    pub fn new(prefix: &str, description: &str) -> Self {
        Self {
            prefix: prefix.to_lowercase(),
            description: description.to_lowercase(),
        }
    }
}

/// Match rows using the same precedence the original launcher uses:
/// 1. prefix starts with the first word (in config order)
/// 2. fuzzy match of the whole query against prefix/description
/// 3. fuzzy match of the first word against prefix/description
pub struct Matcher {
    matcher: SkimMatcherV2,
    entries: Vec<Entry>,
}

impl Matcher {
    pub fn new(entries: Vec<Entry>) -> Self {
        Self {
            matcher: SkimMatcherV2::default(),
            entries,
        }
    }

    pub fn filter(&self, input: &str) -> Vec<usize> {
        let query = input.to_lowercase();
        let query_prefix = query.split_whitespace().next().unwrap_or("");
        if query_prefix.is_empty() {
            return (0..self.entries.len()).collect();
        }

        let query_is_first_word = query == query_prefix;
        let mut ordered = Vec::new();
        let mut whole_matches = Vec::new();
        let mut first_word_matches = Vec::new();

        for (index, entry) in self.entries.iter().enumerate() {
            if entry.prefix.starts_with(query_prefix) {
                ordered.push(index);
                continue;
            }

            let whole_score = self
                .matcher
                .fuzzy_match(&entry.prefix, &query)
                .max(self.matcher.fuzzy_match(&entry.description, &query));
            if let Some(score) = whole_score {
                whole_matches.push((score, index));
                continue;
            }

            if !query_is_first_word {
                let first_word_score = self
                    .matcher
                    .fuzzy_match(&entry.prefix, query_prefix)
                    .max(self.matcher.fuzzy_match(&entry.description, query_prefix));
                if let Some(score) = first_word_score {
                    first_word_matches.push((score, index));
                }
            }
        }

        // Stable sort keeps configuration order for ties.
        whole_matches.sort_by_key(|entry| std::cmp::Reverse(entry.0));
        first_word_matches.sort_by_key(|entry| std::cmp::Reverse(entry.0));
        ordered.extend(whole_matches.into_iter().map(|(_, index)| index));
        ordered.extend(first_word_matches.into_iter().map(|(_, index)| index));
        ordered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matcher() -> Matcher {
        Matcher::new(vec![
            Entry::new("gg", "google search"),
            Entry::new("app", "desktop programs"),
            Entry::new("aw", "search archwiki"),
            Entry::new("pac", "search packages"),
        ])
    }

    #[test]
    fn empty_query_returns_everything_in_order() {
        assert_eq!(matcher().filter(""), vec![0, 1, 2, 3]);
    }

    #[test]
    fn prefix_matches_come_first() {
        assert_eq!(matcher().filter("pa")[0], 3);
    }

    #[test]
    fn matches_description_after_prefix() {
        assert!(matcher().filter("google").contains(&0));
    }

    #[test]
    fn multi_word_query_falls_back_to_first_word() {
        let result = matcher().filter("gg rust");
        assert!(result.contains(&0));
    }
}
