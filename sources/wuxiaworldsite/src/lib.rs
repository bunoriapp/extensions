use bunori_sdk::scraper::ElementRef;
use bunori_sdk::*;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct WuxiaWorldSiteSource;

impl WuxiaWorldSiteSource {
    fn abs_url(base_url: &str, href: &str) -> String {
        let href = href.trim();
        if href.starts_with("http://") || href.starts_with("https://") {
            href.to_string()
        } else {
            format!(
                "{}/{}",
                base_url.trim_end_matches('/'),
                href.trim_start_matches('/')
            )
        }
    }

    fn url_encode(input: &str) -> String {
        let mut out = String::with_capacity(input.len() * 2);
        for b in input.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    out.push(b as char);
                }
                b' ' => out.push_str("%20"),
                _ => out.push_str(&format!("%{:02X}", b)),
            }
        }
        out
    }

    fn percent_decode(input: &str) -> String {
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let (Some(h), Some(l)) = (
                    (bytes[i + 1] as char).to_digit(16),
                    (bytes[i + 2] as char).to_digit(16),
                ) {
                    out.push(((h << 4) | l) as u8);
                    i += 3;
                    continue;
                }
            } else if bytes[i] == b'+' {
                out.push(b' ');
                i += 1;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn decode_image_url(base_url: &str, raw: &str) -> String {
        let trimmed = raw.trim();
        let candidate = trimmed
            .split(',')
            .next()
            .unwrap_or(trimmed)
            .split_whitespace()
            .next()
            .unwrap_or(trimmed);

        if let Some(idx) = candidate.find("/_next/image?") {
            let query = &candidate[idx + "/_next/image?".len()..];
            for part in query.split('&') {
                if let Some(val) = part.strip_prefix("url=") {
                    let decoded = Self::percent_decode(val);
                    if !decoded.is_empty() {
                        return Self::abs_url(base_url, &decoded);
                    }
                }
            }
        }

        Self::abs_url(base_url, candidate)
    }

    fn parse_novel_cards(doc: &Html, base_url: &str) -> Result<Vec<SearchResultDto>, String> {
        let link_sel = Selector::parse("a[href^='/novel/'][aria-label]")
            .map_err(|e| e.to_string())?;
        let img_sel = Selector::parse("img").map_err(|e| e.to_string())?;
        let author_sel = Selector::parse("a[href^='/novels-list?author=']")
            .map_err(|e| e.to_string())?;

        let mut results = Vec::new();
        let mut seen = HashSet::new();

        for a in doc.select(&link_sel) {
            let Some(href) = a.value().attr("href") else {
                continue;
            };
            let slug = href
                .trim_start_matches("/novel/")
                .split(['?', '#'])
                .next()
                .unwrap_or("")
                .trim_matches('/');
            if slug.is_empty() || slug.contains('/') {
                continue;
            }

            let url = format!("{}/novel/{}", base_url.trim_end_matches('/'), slug);
            if !seen.insert(url.clone()) {
                continue;
            }

            let title = a
                .value()
                .attr("aria-label")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| a.text().collect::<Vec<_>>().join("").trim().to_string());
            if title.is_empty() {
                continue;
            }

            let parent_el = a.parent().and_then(ElementRef::wrap);
            let cover_url = a
                .select(&img_sel)
                .next()
                .or_else(|| parent_el.and_then(|p| p.select(&img_sel).next()))
                .and_then(|img| {
                    img.value()
                        .attr("src")
                        .or_else(|| img.value().attr("srcset"))
                        .or_else(|| img.value().attr("data-src"))
                })
                .filter(|s| !s.is_empty() && !s.starts_with("data:"))
                .map(|s| Self::decode_image_url(base_url, s));

            let author = parent_el
                .and_then(|p| p.select(&author_sel).next())
                .map(|el| el.text().collect::<Vec<_>>().join("").trim().to_string())
                .filter(|s| !s.is_empty());

            results.push(SearchResultDto {
                url,
                title,
                cover_url,
                author,
            });
        }

        Ok(results)
    }

    fn extract_slug(novel_url: &str) -> String {
        let clean = novel_url.split(['?', '#']).next().unwrap_or(novel_url);
        if let Some(idx) = clean.find("/novel/") {
            let rest = &clean[idx + "/novel/".len()..];
            return rest.split('/').next().unwrap_or("").trim().to_string();
        }
        clean
            .trim_end_matches('/')
            .split('/')
            .last()
            .unwrap_or("")
            .trim()
            .to_string()
    }

    fn extract_total_pages(html: &str, doc: &Html) -> i32 {
        let mut max_page = 1;

        for marker in &["\\\"totalPages\\\":", "\"totalPages\":"] {
            if let Some(idx) = html.find(marker) {
                let digits: String = html[idx + marker.len()..]
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(p) = digits.parse::<i32>() {
                    if p > max_page {
                        max_page = p;
                    }
                }
            }
        }

        if let Ok(sel) = Selector::parse("a[href*='/chapters?page=']") {
            for a in doc.select(&sel) {
                if let Some(href) = a.value().attr("href") {
                    if let Some(idx) = href.find("page=") {
                        let digits: String = href[idx + 5..]
                            .chars()
                            .take_while(|c| c.is_ascii_digit())
                            .collect();
                        if let Ok(p) = digits.parse::<i32>() {
                            if p > max_page {
                                max_page = p;
                            }
                        }
                    }
                }
            }
        }

        max_page
    }

    fn parse_chapters_from_doc(
        doc: &Html,
        base_url: &str,
        slug: &str,
        seen: &mut HashSet<String>,
        chapters: &mut Vec<ChapterDto>,
    ) {
        let prefix = format!("/novel/{}/chapter-", slug);
        let selector_str = format!("a[href^='{}']", prefix);
        let Ok(link_sel) = Selector::parse(&selector_str) else {
            return;
        };
        let num_sel = Selector::parse("span.font-mono").ok();
        let name_sel = Selector::parse("span.font-medium").ok();
        let date_sel = Selector::parse("span.text-xs").ok();

        for a in doc.select(&link_sel) {
            let Some(href) = a.value().attr("href") else {
                continue;
            };
            let url = Self::abs_url(base_url, href);
            if !seen.insert(url.clone()) {
                continue;
            }

            let num_label = num_sel
                .as_ref()
                .and_then(|s| a.select(s).next())
                .map(|el| el.text().collect::<Vec<_>>().join("").trim().to_string())
                .unwrap_or_default();

            let name_label = name_sel
                .as_ref()
                .and_then(|s| a.select(s).next())
                .map(|el| el.text().collect::<Vec<_>>().join("").trim().to_string())
                .unwrap_or_default();

            let title = if !num_label.is_empty() && !name_label.is_empty() {
                let lower = name_label.to_lowercase();
                if lower.starts_with("chapter ") || lower.starts_with("ch.") {
                    name_label
                } else {
                    format!("{} - {}", num_label, name_label)
                }
            } else if !name_label.is_empty() {
                name_label
            } else if !num_label.is_empty() {
                num_label
            } else {
                a.text().collect::<Vec<_>>().join(" ").trim().to_string()
            };

            let release_date = date_sel
                .as_ref()
                .and_then(|s| a.select(s).next())
                .map(|el| el.text().collect::<Vec<_>>().join("").trim().to_string())
                .filter(|s| !s.is_empty());

            let next_idx = (chapters.len() + 1) as i32;
            chapters.push(ChapterDto {
                url,
                title: if title.is_empty() {
                    format!("Chapter {}", next_idx)
                } else {
                    title
                },
                index: next_idx,
                release_date,
                scanlation: None,
            });
        }
    }

    fn strip_tags(content: &mut String, tags: &[&str]) {
        for tag in tags {
            let open = format!("<{}", tag);
            let close = format!("</{}>", tag);
            while let Some(s) = content.find(&open) {
                if let Some(e) = content[s..].find(&close) {
                    content.replace_range(s..s + e + close.len(), "");
                } else {
                    break;
                }
            }
        }
    }
}

impl Source for WuxiaWorldSiteSource {
    fn metadata(&self) -> SourceMetadata {
        serde_json::from_str(include_str!("../manifest.json")).expect("Invalid manifest.json")
    }

    fn search(&self, query: &str, page: i32) -> Result<Vec<SearchResultDto>, String> {
        let meta = self.metadata();
        let page = page.max(1);
        let search_url = format!(
            "{}/novels-list?search={}&page={}",
            meta.base_url.trim_end_matches('/'),
            Self::url_encode(query.trim()),
            page
        );
        let doc = host::document(&search_url, None)?;
        Self::parse_novel_cards(&doc, &meta.base_url)
    }

    fn get_novel_details(&self, novel_url: &str) -> Result<NovelDto, String> {
        let meta = self.metadata();
        let base_url = meta.base_url.trim_end_matches('/');
        let clean_url = novel_url.split(['?', '#']).next().unwrap_or(novel_url).trim_end_matches('/');
        let slug = Self::extract_slug(clean_url);

        let html = host::get(clean_url, None)?;
        let doc = Html::parse_document(&html);

        let title_sel = Selector::parse("h1").map_err(|e| e.to_string())?;
        let author_sel = Selector::parse("a[href^='/novels-list?author=']")
            .map_err(|e| e.to_string())?;
        let og_img_sel = Selector::parse("meta[property='og:image']")
            .map_err(|e| e.to_string())?;
        let desc_sel = Selector::parse("#novel-synopsis-content")
            .map_err(|e| e.to_string())?;
        let p_sel = Selector::parse("p").map_err(|e| e.to_string())?;
        let genre_sel = Selector::parse("a[href^='/novels-list?genre=']")
            .map_err(|e| e.to_string())?;
        let badge_sel = Selector::parse("span[data-slot='badge']")
            .map_err(|e| e.to_string())?;

        let title = doc
            .select(&title_sel)
            .next()
            .map(|el| el.text().collect::<Vec<_>>().join("").trim().to_string())
            .unwrap_or_default();

        let author = doc
            .select(&author_sel)
            .next()
            .map(|el| el.text().collect::<Vec<_>>().join("").trim().to_string())
            .filter(|s| !s.is_empty());

        let cover_url = doc
            .select(&og_img_sel)
            .next()
            .and_then(|m| m.value().attr("content"))
            .filter(|s| !s.is_empty())
            .map(|s| Self::decode_image_url(base_url, s));

        let description = doc.select(&desc_sel).next().and_then(|el| {
            let paragraphs: Vec<String> = el
                .select(&p_sel)
                .map(|p| p.text().collect::<Vec<_>>().join("").trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let text = if !paragraphs.is_empty() {
                paragraphs.join("\n\n")
            } else {
                el.text().collect::<Vec<_>>().join("").trim().to_string()
            };
            if text.is_empty() { None } else { Some(text) }
        });

        let mut genres = Vec::new();
        for el in doc.select(&genre_sel) {
            let g = el.text().collect::<Vec<_>>().join("").trim().to_string();
            if !g.is_empty() && !genres.contains(&g) {
                genres.push(g);
            }
        }

        let status = doc
            .select(&badge_sel)
            .map(|el| el.text().collect::<Vec<_>>().join("").trim().to_string())
            .find(|s| {
                matches!(
                    s.to_lowercase().as_str(),
                    "ongoing" | "completed" | "hiatus" | "cancelled" | "canceled"
                )
            });

        let mut chapters = Vec::new();
        let mut seen = HashSet::new();

        if !slug.is_empty() {
            let first_url = format!("{}/chapters?page=1", clean_url);
            match host::get(&first_url, None) {
                Ok(ch_html) => {
                    let ch_doc = Html::parse_document(&ch_html);
                    let total_pages = Self::extract_total_pages(&ch_html, &ch_doc);
                    log_info!(
                        "[{}] Found {} chapter page(s) for {}",
                        meta.id,
                        total_pages,
                        slug
                    );
                    Self::parse_chapters_from_doc(&ch_doc, base_url, &slug, &mut seen, &mut chapters);

                    for page in 2..=total_pages {
                        let page_url = format!("{}/chapters?page={}", clean_url, page);
                        match host::document(&page_url, None) {
                            Ok(page_doc) => {
                                let before = chapters.len();
                                Self::parse_chapters_from_doc(
                                    &page_doc,
                                    base_url,
                                    &slug,
                                    &mut seen,
                                    &mut chapters,
                                );
                                if chapters.len() == before {
                                    break;
                                }
                            }
                            Err(e) => {
                                log_error!(
                                    "[{}] Failed to fetch chapter page {} for {}: {}",
                                    meta.id,
                                    page,
                                    slug,
                                    e
                                );
                            }
                        }
                    }
                }
                Err(e) => {
                    log_error!("[{}] Failed to fetch chapter list {}: {}", meta.id, first_url, e);
                }
            }

            if chapters.is_empty() {
                Self::parse_chapters_from_doc(&doc, base_url, &slug, &mut seen, &mut chapters);
            }
        }

        Ok(NovelDto {
            url: clean_url.to_string(),
            title,
            author,
            cover_url,
            description,
            status,
            genres,
            chapters,
            extra: HashMap::new(),
        })
    }

    fn get_chapter_content(&self, chapter_url: &str) -> Result<Option<String>, String> {
        let html = host::get(chapter_url, None)?;
        let doc = Html::parse_document(&html);

        for sel_str in &[".content-rendered", "article.chapter-content"] {
            if let Ok(sel) = Selector::parse(sel_str) {
                if let Some(el) = doc.select(&sel).next() {
                    let mut content = el.inner_html();
                    Self::strip_tags(
                        &mut content,
                        &["script", "style", "ins", "iframe", "button", "noscript"],
                    );
                    let trimmed = content.trim().to_string();
                    if !trimmed.is_empty() {
                        return Ok(Some(trimmed));
                    }
                }
            }
        }

        Ok(None)
    }

    fn get_listings(&self) -> Vec<ListingDto> {
        vec![
            ListingDto {
                id: "latest".into(),
                name: "Latest Updates".into(),
            },
            ListingDto {
                id: "popular".into(),
                name: "Highest Rated".into(),
            },
            ListingDto {
                id: "new".into(),
                name: "New Novels".into(),
            },
            ListingDto {
                id: "most-chapters".into(),
                name: "Most Chapters".into(),
            },
            ListingDto {
                id: "completed".into(),
                name: "Completed".into(),
            },
        ]
    }

    fn get_listing_novels(
        &self,
        listing_id: &str,
        page: i32,
    ) -> Result<Vec<SearchResultDto>, String> {
        let meta = self.metadata();
        let base = meta.base_url.trim_end_matches('/');
        let page = page.max(1);

        let url = match listing_id {
            "latest" => format!("{}/latest-updates?page={}", base, page),
            "new" => format!("{}/novels-list?sortBy=createdAt&sortOrder=desc&page={}", base, page),
            "most-chapters" => format!(
                "{}/novels-list?sortBy=chapterCount&sortOrder=desc&page={}",
                base, page
            ),
            "completed" => format!(
                "{}/novels-list?status=COMPLETED&sortBy=rating&sortOrder=desc&page={}",
                base, page
            ),
            _ => format!("{}/novels-list?sortBy=rating&sortOrder=desc&page={}", base, page),
        };

        let doc = host::document(&url, None)?;
        Self::parse_novel_cards(&doc, &meta.base_url)
    }
}

export_source!(WuxiaWorldSiteSource);
