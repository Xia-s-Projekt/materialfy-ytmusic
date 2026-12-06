//! Home feed (`FEmusic_home`) parser modeled on Metrolist (`YouTubeBrowseOperations` & `YouTubeResponseParser`).

use serde_json::Value;

use md3_model::{HomeChip, HomeShelf};

use crate::artwork::pick_best_thumbnail;
use crate::parsers::item::{
    ParsedItem, browse_id_of, browse_params_of, parse_responsive_list_item, parse_two_row_item,
    run_text,
};

#[derive(Clone, Debug, Default)]
pub struct HomePage {
    pub chips: Vec<HomeChip>,
    pub shelves: Vec<HomeShelf>,
    pub continuation: Option<String>,
}

fn section_list_of(resp: &Value) -> Option<&Value> {
    if let Some(slc) = resp.pointer("/continuationContents/sectionListContinuation") {
        return Some(slc);
    }
    if let Some(tabs) = resp
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs")
        .and_then(Value::as_array)
    {
        for tab in tabs {
            if let Some(sl) = tab.pointer("/tabRenderer/content/sectionListRenderer") {
                return Some(sl);
            }
        }
    }
    resp.pointer("/contents/sectionListRenderer")
}

fn continuation_token(node: &Value) -> Option<String> {
    node.pointer("/continuations/0/nextContinuationData/continuation")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_chips(section_list: &Value) -> Vec<HomeChip> {
    let mut out = Vec::new();
    let Some(chips) = section_list
        .pointer("/header/chipCloudRenderer/chips")
        .and_then(Value::as_array)
    else {
        return out;
    };
    for c in chips {
        let Some(r) = c.get("chipCloudChipRenderer") else {
            continue;
        };
        let title = r.get("text").map(run_text).unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let nav = r.get("navigationEndpoint").unwrap_or(&Value::Null);
        let browse_id = browse_id_of(nav).to_string();
        let params = browse_params_of(nav).to_string();
        if browse_id.is_empty() && params.is_empty() {
            continue;
        }
        let key = format!("{browse_id}:{params}");
        out.push(HomeChip {
            key,
            title,
            browse_id: if browse_id.is_empty() {
                "FEmusic_home".to_string()
            } else {
                browse_id
            },
            params,
        });
    }
    out
}

fn parse_shelf_items(contents: &[Value]) -> Vec<ParsedItem> {
    let mut out = Vec::new();
    for entry in contents {
        if let Some(r) = entry.get("musicResponsiveListItemRenderer") {
            if let Some(item) = parse_responsive_list_item(r) {
                out.push(item);
            }
        } else if let Some(r) = entry.get("musicTwoRowItemRenderer") {
            if let Some(item) = parse_two_row_item(r) {
                out.push(item);
            }
        }
    }
    out
}

fn parse_carousel_shelf(shelf: &Value) -> Option<HomeShelf> {
    let header = shelf
        .pointer("/header/musicCarouselShelfBasicHeaderRenderer")
        .or_else(|| shelf.pointer("/header/musicImmersiveCarouselShelfBasicHeaderRenderer"))
        .or_else(|| shelf.pointer("/header/musicImmersiveCarouselShelfHeaderRenderer"))
        .unwrap_or(&Value::Null);

    let title = header
        .get("title")
        .map(run_text)
        .filter(|s| !s.is_empty())
        .or_else(|| shelf.get("title").map(run_text))
        .unwrap_or_default();
    if title.is_empty() {
        return None;
    }

    let strapline = header.get("strapline").map(run_text).unwrap_or_default();
    let header_cover = header
        .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        .and_then(Value::as_array)
        .map(|t| pick_best_thumbnail(t, 128))
        .unwrap_or_default();

    let nav = header
        .pointer("/moreContentButton/buttonRenderer/navigationEndpoint")
        .or_else(|| header.pointer("/title/runs/0/navigationEndpoint"))
        .unwrap_or(&Value::Null);
    let browse_id = browse_id_of(nav).to_string();
    let browse_params = browse_params_of(nav).to_string();

    let num_items_per_column = shelf
        .get("numItemsPerColumn")
        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse::<u64>().ok()))
        .unwrap_or(0) as u32;

    let raw_contents = shelf
        .get("contents")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let has_responsive = raw_contents
        .iter()
        .any(|c| c.get("musicResponsiveListItemRenderer").is_some());

    // Moods & Genres navigation buttons (`musicNavigationButtonRenderer`)
    let mut moods: Vec<Value> = Vec::new();
    for entry in raw_contents {
        if let Some(btn) = entry.get("musicNavigationButtonRenderer") {
            let label = btn.get("buttonText").map(run_text).unwrap_or_default();
            if label.is_empty() {
                continue;
            }
            let nav = btn.get("clickCommand").unwrap_or(&Value::Null);
            let bid = browse_id_of(nav);
            let bparams = browse_params_of(nav);
            let color = btn
                .pointer("/solid/leftStripeColor")
                .and_then(Value::as_u64)
                .map(|c| format!("#{:06x}", c & 0x00FF_FFFF))
                .unwrap_or_default();
            moods.push(serde_json::json!({
                "kind": "mood",
                "title": label,
                "browseId": bid,
                "params": bparams,
                "accentColor": color,
            }));
        }
    }
    if !moods.is_empty() {
        return Some(HomeShelf {
            key: format!("{title}:moods"),
            title,
            kind: "moods".to_string(),
            strapline,
            header_cover,
            browse_id,
            browse_params,
            num_items_per_column: if num_items_per_column > 0 { num_items_per_column } else { 4 },
            items: moods,
        });
    }

    let parsed = parse_shelf_items(raw_contents);
    if parsed.is_empty() {
        return None;
    }

    let video_count = parsed
        .iter()
        .filter(|p| matches!(p, ParsedItem::Track(_, true, _)))
        .count();
    let all_videos = video_count == parsed.len();
    let mostly_videos = video_count > 0 && video_count * 2 >= parsed.len();
    let all_artists = parsed.iter().all(|p| matches!(p, ParsedItem::Artist(_, _)));
    let all_episodes = parsed.iter().all(|p| matches!(p, ParsedItem::Episode(_)));
    let all_tracks = parsed.iter().all(|p| matches!(p, ParsedItem::Track(_, _, _)));

    let kind = if all_episodes {
        "episode".to_string()
    } else if all_artists {
        "artists".to_string()
    } else if num_items_per_column >= 2 || (has_responsive && all_tracks) {
        "quick_picks".to_string()
    } else if all_videos || mostly_videos {
        "videos".to_string()
    } else {
        "tiles".to_string()
    };

    let items: Vec<Value> = parsed.into_iter().map(|p| p.to_home_json().1).collect();

    Some(HomeShelf {
        key: format!("{title}:{kind}"),
        title,
        kind,
        strapline,
        header_cover,
        browse_id,
        browse_params,
        num_items_per_column: if num_items_per_column > 0 {
            num_items_per_column
        } else if has_responsive {
            4
        } else {
            1
        },
        items,
    })
}

/// Parse a `browse("FEmusic_home")` or continuation response into `HomePage`.
pub fn parse_home_page(resp: &Value) -> HomePage {
    let Some(sl) = section_list_of(resp) else {
        return HomePage::default();
    };
    let chips = parse_chips(sl);
    let continuation = continuation_token(sl);
    let mut shelves = Vec::new();

    if let Some(contents) = sl.get("contents").and_then(Value::as_array) {
        for section in contents {
            if let Some(carousel) = section
                .get("musicCarouselShelfRenderer")
                .or_else(|| section.get("musicImmersiveCarouselShelfRenderer"))
            {
                if let Some(shelf) = parse_carousel_shelf(carousel) {
                    shelves.push(shelf);
                }
            } else if let Some(list_shelf) = section.get("musicShelfRenderer") {
                if let Some(shelf) = parse_carousel_shelf(list_shelf) {
                    shelves.push(shelf);
                }
            }
        }
    }

    HomePage {
        chips,
        shelves,
        continuation,
    }
}
