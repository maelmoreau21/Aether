//! Close titles for a search that matches nothing: a typo, a missing accent, a forgotten word or
//! words in another order.
//!
//! The exact search always wins: this only runs when no accessible film or series matches it. SQL
//! narrows the titles to those sharing a fragment with the search, Rust ranks them, then the usual
//! catalogue page is asked for these works only, so permissions, parental policy, availability and
//! filters apply exactly as everywhere else.

use super::{CatalogueFilter, catalogue_page_shared};
use crate::identity::IdentityStore;
use serde_json::{Value, json};
use sqlx::Execute;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// Titles proposed at most.
const MAX_WORKS: usize = 24;
/// Fragments sent to SQL at most: a long search does not become an unbounded query.
const MAX_FRAGMENTS: usize = 32;
const MAX_TOKENS: usize = 12;
/// Rows ranked at most.
const MAX_CANDIDATES: i64 = 20_000;

/// Lowercase letters without the accents used by the languages Aether indexes, so that "amelie"
/// and "Amélie" compare equal.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'ç' | 'ć' | 'č' => out.push('c'),
            'ď' | 'đ' => out.push('d'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => out.push('e'),
            'ğ' => out.push('g'),
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => out.push('i'),
            'ł' => out.push('l'),
            'ñ' | 'ń' | 'ň' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => out.push('o'),
            'ř' => out.push('r'),
            'ś' | 'š' | 'ş' | 'ș' => out.push('s'),
            'ť' | 'ţ' | 'ț' => out.push('t'),
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'ź' | 'ż' | 'ž' => out.push('z'),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            'ß' => out.push_str("ss"),
            // Combining marks left by decomposed text.
            '\u{300}'..='\u{36f}' => {}
            _ => out.push(c),
        }
    }
    out
}

fn tokens(text: &str) -> Vec<Vec<char>> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .take(MAX_TOKENS)
        .map(|token| token.chars().collect())
        .collect()
}

/// Typos accepted in a word: none in a short one, where another word is one letter away.
fn allowed(length: usize) -> usize {
    match length {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// Edits (insertion, deletion, substitution, swap of two neighbours) from `typed` to `word`, or to
/// the closest beginning of `word` when `prefix`. `None` above `limit`.
fn distance(typed: &[char], word: &[char], limit: usize, prefix: bool) -> Option<usize> {
    if typed.len() > word.len() + limit || (!prefix && word.len() > typed.len() + limit) {
        return None;
    }
    // The letters of a prefix match beyond the accepted edits cannot matter.
    let word = &word[..word.len().min(typed.len() + limit)];
    let mut before: Vec<usize> = Vec::new();
    let mut previous: Vec<usize> = (0..=word.len()).collect();
    for (i, a) in typed.iter().enumerate() {
        let mut current = vec![i + 1; word.len() + 1];
        for (j, b) in word.iter().enumerate() {
            let mut best = (previous[j] + usize::from(a != b))
                .min(previous[j + 1] + 1)
                .min(current[j] + 1);
            if i > 0 && j > 0 && *a == word[j - 1] && typed[i - 1] == *b {
                best = best.min(before[j - 1] + 1);
            }
            current[j + 1] = best;
        }
        if current.iter().all(|value| *value > limit) {
            return None;
        }
        before = std::mem::replace(&mut previous, current);
    }
    let edits = if prefix {
        previous.iter().copied().min()?
    } else {
        *previous.last()?
    };
    (edits <= limit).then_some(edits)
}

struct Typed {
    words: Vec<Vec<char>>,
    joined: Vec<char>,
}

impl Typed {
    fn new(search: &str) -> Option<Self> {
        let words = tokens(&plain(search));
        let joined: Vec<char> = words.iter().flatten().copied().collect();
        words
            .iter()
            .any(|word| word.len() >= 3)
            .then_some(Self { words, joined })
    }

    /// Distance to a title, `None` when it is not close. Smaller is closer.
    fn score(&self, title: &str) -> Option<usize> {
        let title = tokens(&plain(title));
        let joined: Vec<char> = title.iter().flatten().copied().collect();
        // "spiderman" for "Spider-Man", "walle" for "WALL-E".
        let as_one = distance(&self.joined, &joined, allowed(self.joined.len()), true);
        let mut total = 0;
        let mut matched = false;
        let last = self.words.len() - 1;
        for (index, word) in self.words.iter().enumerate() {
            let limit = allowed(word.len());
            let best = title
                .iter()
                // The last word may still be being typed.
                .filter_map(|other| distance(word, other, limit, index == last))
                .min();
            match best {
                Some(edits) => {
                    total += edits;
                    matched |= word.len() >= 3;
                }
                // "le", "the", "3": a small word that is not in the title only ranks it lower.
                None if word.len() <= 3 => total += 1,
                None => return as_one,
            }
        }
        let by_words = matched.then_some(total);
        match (by_words, as_one) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

/// Pieces a close title is expected to contain: every run of three letters, plus the swaps of two
/// neighbours in a short word, which leave no such run ("dnue" for "Dune").
fn fragments(search: &str) -> Vec<String> {
    let mut out = BTreeSet::new();
    // Titles are stored with their accents: both spellings of the search are looked for.
    for text in [search.to_lowercase(), plain(search)] {
        for word in tokens(&text) {
            for run in word.windows(3) {
                out.insert(run.iter().collect::<String>());
            }
            if (4..=5).contains(&word.len()) {
                for index in 0..word.len() - 1 {
                    let mut swapped = word.clone();
                    swapped.swap(index, index + 1);
                    out.insert(swapped.iter().collect());
                }
            }
        }
    }
    out.into_iter().take(MAX_FRAGMENTS).collect()
}

/// The works whose titles are closest to `search`, closest first.
async fn closest(
    store: &IdentityStore,
    visible: &[String],
    kind: Option<&str>,
    search: &str,
) -> Result<Vec<String>, sqlx::Error> {
    let Some(typed) = Typed::new(search) else {
        return Ok(Vec::new());
    };
    let fragments = fragments(search);
    if fragments.is_empty() {
        return Ok(Vec::new());
    }
    let mut builder = sqlx::QueryBuilder::<sqlx::Any>::new("");
    for (index, (from, column)) in [
        ("inventory_works w", "w.display_title_sort"),
        (
            "work_search_titles st JOIN inventory_works w ON w.id=st.work_id",
            "st.title_search",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        builder.push(if index > 0 { " UNION ALL " } else { "" });
        builder.push(format!(
            "SELECT w.id AS id, {column} AS title FROM {from} WHERE w.library_id IN ("
        ));
        let mut ids = builder.separated(",");
        for library in visible {
            ids.push_bind(library);
        }
        ids.push_unseparated(") AND w.kind IN (");
        builder.push(match kind {
            Some("film") => "'film'",
            Some(_) => "'series'",
            None => "'film','series'",
        });
        builder.push(") AND (");
        for (position, fragment) in fragments.iter().enumerate() {
            builder.push(if position > 0 { " OR " } else { "" });
            builder.push(format!("instr({column}, "));
            builder.push_bind(fragment.clone());
            builder.push(")>0");
        }
        builder.push(")");
    }
    builder.push(" LIMIT ").push_bind(MAX_CANDIDATES);
    let sql = crate::database::normalize_sql(builder.sql().as_str());
    let arguments = builder
        .build()
        .take_arguments()
        .map_err(sqlx::Error::Encode)?
        .unwrap_or_default();
    let rows: Vec<(String, String)> =
        sqlx::query_as_with::<sqlx::Any, _, _>(sqlx::AssertSqlSafe(sql), arguments)
            .fetch_all(&store.pool)
            .await?;

    // A work is ranked by its closest title; on a tie the shorter title is the nearer one.
    let mut ranked: HashMap<String, (usize, usize)> = HashMap::new();
    for (id, title) in rows {
        if let Some(score) = typed.score(&title) {
            let rank = (score, title.chars().count());
            ranked
                .entry(id)
                .and_modify(|current| *current = rank.min(*current))
                .or_insert(rank);
        }
    }
    let mut ranked: Vec<_> = ranked.into_iter().map(|(id, rank)| (rank, id)).collect();
    ranked.sort();
    // One very close title is the answer: do not bury it under vaguer ones.
    let limit = ranked.first().map_or(0, |((score, _), _)| score + 1);
    ranked.retain(|((score, _), _)| *score <= limit);
    ranked.truncate(MAX_WORKS);
    Ok(ranked.into_iter().map(|(_, id)| id).collect())
}

/// The first page of a search that matched nothing, filled with the closest titles and marked
/// `approximate`. `None` when the search has exact matches in the other kind, or nothing close.
pub async fn approximate_page(
    store: &IdentityStore,
    visible: &[String],
    kind: Option<&str>,
    search: &str,
    limit: usize,
    filter: &CatalogueFilter,
) -> Result<Option<Arc<Value>>, sqlx::Error> {
    if kind.is_some() {
        let any = catalogue_page_shared(
            store,
            visible,
            None,
            search,
            "title-asc",
            0,
            1,
            filter,
            false,
        )
        .await?;
        if any["items"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        {
            return Ok(None);
        }
    }
    let ids = closest(store, visible, kind, search).await?;
    if ids.is_empty() {
        return Ok(None);
    }
    let filter = CatalogueFilter {
        works: Some(ids.clone()),
        ..filter.clone()
    };
    let page = catalogue_page_shared(
        store,
        visible,
        kind,
        "",
        "title-asc",
        0,
        MAX_WORKS,
        &filter,
        false,
    )
    .await?;
    let mut items = page["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        return Ok(None);
    }
    items.sort_by_key(|item| {
        ids.iter()
            .position(|id| item["id"].as_str() == Some(id))
            .unwrap_or(usize::MAX)
    });
    items.truncate(limit);
    Ok(Some(Arc::new(json!({
        "items": items,
        "total": items.len(),
        "hasMore": false,
        "offset": 0,
        "limit": limit,
        "approximate": true,
        "mode": page["mode"],
        "notice": page["notice"],
    }))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(search: &str, title: &str) -> Option<usize> {
        Typed::new(search)?.score(title)
    }

    #[test]
    fn common_typing_mistakes_stay_close_to_the_title() {
        for (search, title) in [
            ("intersteler", "interstellar"),
            ("interstele", "interstellar"),
            ("amelie", "le fabuleux destin d'amélie poulain"),
            (
                "seigneur anneaux",
                "le seigneur des anneaux : les deux tours",
            ),
            ("anneaux seigneur", "le seigneur des anneaux"),
            ("spiderman", "spider-man"),
            ("spider man", "spiderman"),
            ("matirx", "matrix"),
            ("dnue", "dune"),
            ("harry poter", "harry potter à l'école des sorciers"),
            ("schindler liste", "la liste de schindler"),
        ] {
            assert!(score(search, title).is_some(), "{search} -> {title}");
        }
    }

    #[test]
    fn unrelated_titles_and_short_words_are_not_guessed() {
        for (search, title) in [
            ("dune", "june"),
            ("intersteler", "inception"),
            ("harry poter", "harry brown"),
            ("cat", "car"),
            ("it", "if"),
            ("le", "la haine"),
        ] {
            let found = score(search, title);
            if search == "dune" {
                // One letter apart: close, but never better than the title itself.
                assert!(found > score(search, "dune"));
            } else {
                assert_eq!(found, None, "{search} -> {title}");
            }
        }
    }

    #[test]
    fn every_accepted_mistake_shares_a_fragment_with_its_title() {
        for (search, title) in [
            ("intersteler", "interstellar"),
            ("matirx", "matrix"),
            ("dnue", "dune"),
            ("avtar", "avatar"),
            ("poter", "potter"),
            ("améile", "amélie"),
        ] {
            assert!(
                fragments(search).iter().any(|part| title.contains(part)),
                "{search} -> {title}"
            );
        }
        assert!(fragments(&"abcdefghij ".repeat(20)).len() <= MAX_FRAGMENTS);
        assert!(fragments("%_'\"").is_empty());
    }

    #[test]
    fn distances_count_edits_swaps_and_prefixes() {
        let d = |a: &str, b: &str, prefix| {
            let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
            distance(&a, &b, 2, prefix)
        };
        assert_eq!(d("abcd", "abcd", false), Some(0));
        assert_eq!(d("abdc", "abcd", false), Some(1));
        assert_eq!(d("abc", "abcd", false), Some(1));
        assert_eq!(d("inters", "interstellar", false), None);
        assert_eq!(d("intres", "interstellar", true), Some(1));
        assert_eq!(d("wxyz", "abcd", false), None);
    }
}
