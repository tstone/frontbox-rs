//! Where the fonts in the content folder came from, and adding one from the BitFontMaker2 gallery. A font added from the
//! gallery has a `.credit` file beside it (`fonts/TinyPix.credit` for `fonts/TinyPix.ttf`) saying where it came from, so
//! the console can link back to it.

use frontbox_core::prelude::{Resource, ResourceError, Resources};
use frontbox_scene::Fonts;
use std::sync::Arc;
use ts_rs::TS;

/// Where the BitFontMaker2 gallery is, which each font's page and download are under
const GALLERY: &str = "https://www.pentacom.jp/pentacom/bitfontmaker2/gallery/";

/// Where a font came from: the page it's from, who made it, and the license it's under. A file of one is RON:
///
/// ```text
/// FontCredit(
///   url: "https://www.pentacom.jp/pentacom/bitfontmaker2/gallery/?id=4440",
///   author: "BlastBrothers",
///   license: "Public Domain",
/// )
/// ```
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, TS)]
#[serde(rename = "FontCredit")]
pub struct FontCredit {
  pub url: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  #[ts(optional)]
  pub author: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  #[ts(optional)]
  pub license: Option<String>,
}

impl FontCredit {
  /// The credit of the font named `font`: frontbox's own for one it comes with, or else its `.credit` file. `None` for
  /// a font with neither, or a file that can't be read.
  pub fn of(font: &str, resources: &Resources) -> Option<Self> {
    if let Some(credit) = frontbox_display::font_credit(font) {
      return Some(Self {
        url: credit.url(),
        author: Some(credit.author.into()),
        license: Some(credit.license().into()),
      });
    }
    let name = file_name(font)?;
    resources
      .get::<FontCredits>(&name)
      .ok()
      .map(|credit| FontCredit::clone(&credit))
  }

  fn file(&self) -> Result<String, String> {
    let config = ron::ser::PrettyConfig::new()
      .indentor("  ")
      .new_line("\n")
      .struct_names(true)
      .extensions(ron::extensions::Extensions::IMPLICIT_SOME);
    ron_options()
      .to_string_pretty(self, config)
      .map(|ron| ron + "\n")
      .map_err(|error| error.to_string())
  }
}

/// Adds a font from the BitFontMaker2 gallery to the content folder, by its id there or a link to its page, as
/// `fonts/<its name>.ttf` with its credit beside it. Gives back its name. The machine fetches it, as the gallery doesn't
/// let a page on another site, such as the console, fetch from it. Errors with what to show: no such font, the machine
/// being offline, or a font by that name already being there.
pub fn add_from_gallery(typed: &str, resources: &Resources) -> Result<String, String> {
  let id = gallery_id(typed).ok_or_else(|| format!("\"{}\" isn't a gallery link or a font's id", typed.trim()))?;
  let page_url = format!("{GALLERY}?id={id}");
  let (page, _) = fetch(&page_url)?;
  let page = String::from_utf8_lossy(&page);
  let (title, author) = page_title(&page).ok_or_else(|| format!("The gallery has no font with the id {id}"))?;
  let name = format!("fonts/{}.ttf", file_stem(&title));
  // before downloading it, as the gallery refuses downloads asked for close together
  if resources.path::<Fonts>(&name).is_ok_and(|path| path.exists()) {
    return Err(format!("There's already a font named {name}"));
  }

  let (bytes, content_type) = fetch(&format!("{GALLERY}?action=dl&id={id}"))?;
  if content_type.starts_with("text/html") {
    return Err("The gallery sent a page rather than the font, as it does for a download asked for soon after another. Try again in a minute.".into());
  }
  // a font the scenes can't draw with isn't worth adding
  Fonts::load("", bytes.clone()).map_err(|error| format!("The gallery's download for {id} isn't a font: {error}"))?;

  resources
    .create::<Fonts>(&name, &bytes)
    .map_err(|error| match error {
      ResourceError::Taken { .. } => format!("There's already a font named {name}"),
      error => error.to_string(),
    })?;
  let credit = FontCredit {
    url: page_url,
    author: Some(author),
    license: license(&page),
  };
  let written = credit
    .file()
    .and_then(|file| resources.save::<FontCredits>(&file_name(&name).expect("it ends in .ttf"), file.as_bytes()).map_err(|error| error.to_string()));
  if let Err(error) = written {
    log::warn!(target: "frontbox::console", "Added {name}, without its credit: {error}");
  }
  Ok(name)
}

/// Deletes the credit beside the font named `font`, if it has one
pub fn delete_credit(font: &str, resources: &Resources) -> Result<(), ResourceError> {
  let Some(name) = file_name(font) else {
    return Ok(());
  };
  match resources.delete::<FontCredits>(&name) {
    Err(ResourceError::Missing { .. }) => Ok(()),
    deleted => deleted,
  }
}

/// Moves the credit of the font `from` along with it to `to`. A font without one is fine.
pub fn rename_credit(from: &str, to: &str, resources: &Resources) -> Result<(), ResourceError> {
  let (Some(from), Some(to)) = (file_name(from), file_name(to)) else {
    return Ok(());
  };
  match resources.rename::<FontCredits>(&from, &to) {
    Err(ResourceError::Missing { .. }) => Ok(()),
    moved => moved,
  }
}

/// The `.credit` files beside fonts. Only ever named through the font.
struct FontCredits;

impl Resource for FontCredits {
  type Item = Arc<FontCredit>;
  const NAME: &'static str = "font credit";
  const EXTENSIONS: &'static [&'static str] = &["credit"];

  fn load(_name: &str, bytes: Vec<u8>) -> Result<Self::Item, String> {
    let text = String::from_utf8(bytes).map_err(|_| "it isn't text".to_string())?;
    ron_options()
      .from_str(&text)
      .map(Arc::new)
      .map_err(|error| error.to_string())
  }
}

/// The name of a font's credit file: `fonts/TinyPix.credit` for `fonts/TinyPix.ttf`
fn file_name(font: &str) -> Option<String> {
  let (stem, _) = font.rsplit_once('.')?;
  Some(format!("{stem}.credit"))
}

/// A font's id in the gallery, from its id or a link to its page (`...gallery/?id=4440`)
fn gallery_id(typed: &str) -> Option<u32> {
  let typed = typed.trim();
  let id = match typed.split_once("id=") {
    Some((_, rest)) => rest.split(|c: char| !c.is_ascii_digit()).next()?,
    None => typed,
  };
  id.parse().ok()
}

/// A font page's name and author, from its title: `TinyPix by BlastBrothers / BitFontMaker2`
fn page_title(page: &str) -> Option<(String, String)> {
  let start = page.find("<title>")? + "<title>".len();
  let end = start + page[start..].find("</title>")?;
  let title = page[start..end].trim().strip_suffix("/ BitFontMaker2")?.trim();
  let (name, author) = title.rsplit_once(" by ")?;
  Some((unescape(name.trim()), unescape(author.trim())))
}

/// A font page's license, from its line `license : (Public Domain)`
fn license(page: &str) -> Option<String> {
  let start = page.find("license : (")? + "license : (".len();
  let end = start + page[start..].find(')')?;
  Some(unescape(page[start..end].trim())).filter(|license| !license.is_empty())
}

/// The few HTML entities a font's name or author could have
fn unescape(text: &str) -> String {
  text
    .replace("&amp;", "&")
    .replace("&quot;", "\"")
    .replace("&#039;", "'")
    .replace("&lt;", "<")
    .replace("&gt;", ">")
}

/// A font's name as a file's, keeping letters, digits, `-` and `_`
fn file_stem(name: &str) -> String {
  let stem: String = name
    .chars()
    .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
    .collect();
  if stem.is_empty() { "font".into() } else { stem }
}

/// What's at `url` and its content type, or why it couldn't be had
fn fetch(url: &str) -> Result<(Vec<u8>, String), String> {
  let response = ureq::get(url)
    .timeout(std::time::Duration::from_secs(15))
    .call()
    .map_err(|error| match error {
      ureq::Error::Status(code, _) => format!("The gallery answered {code}"),
      ureq::Error::Transport(_) => "Couldn't reach the BitFontMaker2 gallery. The machine needs to be online.".into(),
    })?;
  let content_type = response.content_type().to_ascii_lowercase();
  let mut bytes = Vec::new();
  std::io::Read::read_to_end(&mut response.into_reader(), &mut bytes).map_err(|error| error.to_string())?;
  Ok((bytes, content_type))
}

/// A field that's there is given as its value (`author: "Me"`), not `Some("Me")`
fn ron_options() -> ron::Options {
  ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_id_is_read_from_a_link_or_on_its_own() {
    assert_eq!(gallery_id("4440"), Some(4440));
    assert_eq!(gallery_id(" https://www.pentacom.jp/pentacom/bitfontmaker2/gallery/?id=246 "), Some(246));
    assert_eq!(gallery_id("gallery/?id=246&x=1"), Some(246));
    assert_eq!(gallery_id("TinyPix"), None);
  }

  #[test]
  fn a_pages_name_author_and_license_are_read_from_it() {
    let page = "<html><head><title>Tiny &amp; Pix by Blast Brothers / BitFontMaker2</title></head>\n\
                <b>Tiny &amp; Pix by Blast Brothers</b><br>license : (Public Domain)</html>";
    assert_eq!(page_title(page), Some(("Tiny & Pix".into(), "Blast Brothers".into())));
    assert_eq!(license(page), Some("Public Domain".into()));
    assert_eq!(page_title("<title>Not found</title>"), None);
  }

  #[test]
  fn a_fonts_file_name_keeps_only_safe_characters() {
    assert_eq!(file_stem("Tiny & Pix!"), "TinyPix");
    assert_eq!(file_stem("&&"), "font");
  }

  #[test]
  fn a_bundled_font_is_credited_and_a_content_one_by_its_file() {
    let folder = std::env::temp_dir().join(format!("frontbox-font-credit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let resources = Resources::new(&folder);
    let bundled = FontCredit::of("frontbox/fonts/TinyPix.ttf", &resources).unwrap();
    assert!(bundled.url.ends_with("?id=4440"));
    assert_eq!(FontCredit::of("fonts/Mine.ttf", &resources), None);

    let credit = FontCredit {
      url: format!("{GALLERY}?id=1"),
      author: Some("Me".into()),
      license: None,
    };
    resources
      .save::<FontCredits>("fonts/Mine.credit", credit.file().unwrap().as_bytes())
      .unwrap();
    assert!(credit.file().unwrap().contains("author: \"Me\""), "a bare value, not Some(...)");
    assert_eq!(FontCredit::of("fonts/Mine.ttf", &resources), Some(credit));
    delete_credit("fonts/Mine.ttf", &resources).unwrap();
    assert_eq!(FontCredit::of("fonts/Mine.ttf", &resources), None);
    let _ = std::fs::remove_dir_all(folder);
  }
}
