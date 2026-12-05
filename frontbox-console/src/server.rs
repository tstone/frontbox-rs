use axum::Router;
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, HeaderName, StatusCode, Uri, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use frontbox_core::prelude::app_tracer::{MusicAuditionRequested, SoundPreviewRequested};
use frontbox_core::prelude::{Found, Resource, ResourceError, Resources};
use frontbox_gfx::scene::{GeneratorFrame, GeneratorSetting, ImageGenerator, ShapeGenerator};
use frontbox_scene::{
  Fonts, GAME_PALETTE, ImageGenerators, Images, Palette, Palettes, Scenes, ShapeGenerators, Sounds,
};
use frontbox_sound::{Music, Track};
use rust_embed::RustEmbed;
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use tokio::sync::broadcast::error::RecvError;

use crate::console_hub::{ConsoleHub, Subscription};
use crate::font_credits::{self, FontCredit};
use crate::macro_player::PlayerInput;
use crate::macros::{Macro, Macros};
use crate::protocol::{
  ClientMessage, FontInfo, GeneratorHandleInfo, GeneratorSettingInfo, ImageGeneratorInfo,
  ImageInfo, MacroInfo, MoveRequest, PaletteInfo, PaletteList, ResourceEntry, ResourceListing, SceneSource,
  ShapeGeneratorInfo,
};
use crate::scene_render::scene_file;

/// The largest image a client can add
const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;
/// The largest sound or music track that can be added: room for ten minutes of an uncompressed WAV
const MAX_AUDIO_BYTES: usize = 256 * 1024 * 1024;

/// The built SolidJS app
#[derive(RustEmbed)]
#[folder = "web/dist"]
#[allow_missing = true]
struct Assets;

pub(crate) async fn serve(hub: ConsoleHub, addr: SocketAddr) {
  let app = Router::new()
    .route("/ws", get(ws_handler))
    .route("/export", get(export))
    .route("/planes/{index}/image", get(plane_image))
    .route("/content/images", get(content_images))
    .route(
      "/content/images/{*name}",
      get(content_image)
        .put(add_content_image)
        .layer(DefaultBodyLimit::max(MAX_IMAGE_BYTES)),
    )
    .route("/content/image-info/{*name}", get(content_image_info))
    .route("/content/sounds", get(content_sounds))
    .route("/content/fonts", get(content_fonts))
    .route("/content/fonts/{*name}", get(content_font))
    .route(
      "/content/font-gallery",
      axum::routing::post(add_font_from_gallery),
    )
    .route("/content/shape-generators", get(content_shape_generators))
    .route("/content/image-generators", get(content_image_generators))
    .route("/content/sounds/{*name}", get(content_sound))
    .route("/content/scenes", get(content_scenes))
    .route(
      "/content/scenes/{*name}",
      get(content_scene)
        .post(add_content_scene)
        .put(save_content_scene)
        .delete(delete_content_scene),
    )
    .route("/content/palettes", get(content_palettes))
    .route(
      "/content/palettes/{*name}",
      axum::routing::put(save_content_palette).delete(delete_content_palette),
    )
    .route("/content/resources", get(content_resources))
    .route(
      "/content/files/{kind}/{*name}",
      axum::routing::delete(delete_content_file)
        .put(add_content_file)
        .layer(DefaultBodyLimit::max(MAX_AUDIO_BYTES)),
    )
    .route("/content/moves", axum::routing::post(move_content_file))
    .route("/content/music/{*name}", get(content_music))
    .route(
      "/content/tracks/{*name}",
      get(content_track).put(save_content_track),
    )
    .route(
      "/content/analysis/{*name}",
      get(content_analysis).post(analyze_content_track),
    )
    .route("/content/macros", get(content_macros))
    .route(
      "/content/macros/{*name}",
      axum::routing::put(save_content_macro).delete(delete_content_macro),
    )
    .fallback(static_handler)
    .with_state(hub);

  let listener = match tokio::net::TcpListener::bind(addr).await {
    Ok(listener) => listener,
    Err(err) => {
      log::error!(target: "frontbox::console", "Unable to bind web console to {addr}: {err}");
      return;
    }
  };
  log::info!(target: "frontbox::console", "Web console listening on http://{addr}");
  if let Err(err) = axum::serve(listener, app).await {
    log::error!(target: "frontbox::console", "Web console stopped: {err}");
  }
}

async fn ws_handler(ws: WebSocketUpgrade, State(hub): State<ConsoleHub>) -> Response {
  ws.on_upgrade(move |socket| client_session(socket, hub))
}

async fn client_session(mut socket: WebSocket, hub: ConsoleHub) {
  // outlives resyncs; dropped when the session ends for any reason
  let mut held = HeldByClient::new(hub.clone());
  // a clip takes a while, and the session carries on in the meantime rather than waiting on it
  let (clip_sender, mut clips) = tokio::sync::mpsc::channel(1);
  'resync: loop {
    let Some(Subscription {
      init,
      events: mut rx,
      mut leds,
      mut displays,
    }) = hub.subscribe()
    else {
      return;
    };
    if socket.send(Message::Text(init)).await.is_err() {
      return;
    }
    for frame in hub.display_frames() {
      if socket.send(Message::Binary(frame)).await.is_err() {
        return;
      }
    }

    loop {
      tokio::select! {
        msg = rx.recv() => match msg {
          Ok(text) => {
            if socket.send(Message::Text(text)).await.is_err() {
              return;
            }
          }
          // client fell too far behind; start it over from a fresh snapshot
          Err(RecvError::Lagged(missed)) => {
            log::warn!(
              target: "frontbox::console",
              "A console client fell {missed} messages behind; sending it everything again"
            );
            continue 'resync;
          }
          Err(RecvError::Closed) => return,
        },

        led_update = leds.recv() => {
          let text = match led_update {
            Ok(text) => Some(text),
            // LED updates only carry what changed, so after skipping some, send every LED's current color
            Err(RecvError::Lagged(_)) => hub.all_leds(),
            Err(RecvError::Closed) => return,
          };
          if let Some(text) = text
            && socket.send(Message::Text(text)).await.is_err()
          {
            return;
          }
        }

        frame = displays.recv() => {
          let frames = match frame {
            Ok(frame) => vec![frame],
            // each is a whole frame, so after skipping some, the newest of each display is all that's needed
            Err(RecvError::Lagged(_)) => hub.display_frames(),
            Err(RecvError::Closed) => return,
          };
          for frame in frames {
            if socket.send(Message::Binary(frame)).await.is_err() {
              return;
            }
          }
        }

        Some(clip) = clips.recv() => {
          if socket.send(clip).await.is_err() {
            return;
          }
        }

        incoming = socket.recv() => match incoming {
          Some(Ok(Message::Text(text))) => match serde_json::from_str::<ClientMessage>(&text) {
            // answered to this client alone; the query runs off the runtime, so it only holds up this session
            Ok(ClientMessage::QueryMetrics) => {
              if let Some(reply) = hub.metric_totals().await
                && socket.send(Message::Text(reply)).await.is_err()
              {
                return;
              }
            }
            Ok(ClientMessage::QueryMetricBars { request, metrics, range, fine, previous }) => {
              if let Some(reply) = hub.metric_bars(request, metrics, range, fine, previous).await
                && socket.send(Message::Text(reply)).await.is_err()
              {
                return;
              }
            }
            Ok(ClientMessage::RenderScene { source, size, time, cycle, reference, seed, music }) => {
              if let Some(reply) = hub.render_scene(source, size, time, cycle, reference, seed, music).await
                && socket.send(Message::Text(reply)).await.is_err()
              {
                return;
              }
            }
            Ok(ClientMessage::RenderClip { id, source, size, cycle, reference, seed, music }) => {
              let hub = hub.clone();
              let clip_sender = clip_sender.clone();
              tokio::spawn(async move {
                if let Some(clip) = hub.render_clip(id, source, size, cycle, reference, seed, music).await {
                  let _ = clip_sender.send(clip).await;
                }
              });
            }
            // awaited, so they reach the machine in the order they were sent
            Ok(ClientMessage::ShowOnMachine { source, time, cycle, seed, playing, music }) => {
              hub.show_on_machine(source, time, cycle, seed, playing, music).await;
            }
            Ok(message) => held.handle(message),
            Err(err) => log::warn!(target: "frontbox::console", "Ignoring a message from a console client: {err}"),
          },
          Some(Ok(_)) => {}
          _ => return,
        },
      }
    }
  }
}

/// Everything the console has, as a JSON file to download, named by when (UTC)
async fn export(State(hub): State<ConsoleHub>) -> Response {
  let Ok(Some(json)) = tokio::task::spawn_blocking(move || hub.export()).await else {
    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
  };
  let stamp = humantime::format_rfc3339_seconds(std::time::SystemTime::now())
    .to_string()
    .replace(':', "-");
  let disposition = format!("attachment; filename=\"frontbox-console-{stamp}.json\"");
  (
    [
      (header::CONTENT_TYPE, "application/json".to_string()),
      (header::CONTENT_DISPOSITION, disposition),
    ],
    json,
  )
    .into_response()
}

/// A plane's image, read from disk on each request so it can be edited while the machine runs
async fn plane_image(Path(index): Path<usize>, State(hub): State<ConsoleHub>) -> Response {
  let Some(path) = hub.plane_image(index) else {
    return StatusCode::NOT_FOUND.into_response();
  };
  match tokio::fs::read(&path).await {
    Ok(bytes) => {
      let mime = mime_guess::from_path(&path).first_or_octet_stream();
      ([(header::CONTENT_TYPE, mime.to_string())], bytes).into_response()
    }
    Err(err) => {
      log::warn!(target: "frontbox::console", "Unable to read plane image {}: {err}", path.display());
      StatusCode::NOT_FOUND.into_response()
    }
  }
}

/// The name of every image in the content folder. An app without one has none.
async fn content_images(State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  match tokio::task::spawn_blocking(move || resources.names::<Images>()).await {
    Ok(names) => Json(names).into_response(),
    Err(err) => {
      log::error!(target: "frontbox::console", "Scanning the content folder stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// An image from the content folder, read from disk on each request so it can be edited while the machine runs
async fn content_image(Path(name): Path<String>, State(hub): State<ConsoleHub>) -> Response {
  let Ok(path) = hub.resources().path::<Images>(&name) else {
    return StatusCode::NOT_FOUND.into_response();
  };
  match tokio::fs::read(&path).await {
    Ok(bytes) => {
      let mime = mime_guess::from_path(&path).first_or_octet_stream();
      ([(header::CONTENT_TYPE, mime.to_string())], bytes).into_response()
    }
    Err(_) => StatusCode::NOT_FOUND.into_response(),
  }
}

/// The size and frames of an image in the content folder. This decodes it if nothing has yet. The reply to a failure is
/// text for showing to whoever chose it.
async fn content_image_info(Path(name): Path<String>, State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  match tokio::task::spawn_blocking(move || resources.get::<Images>(&name)).await {
    Ok(Ok(picture)) => Json(ImageInfo {
      width: picture.width(),
      height: picture.height(),
      frames: picture.frames(),
      duration: picture.duration(),
    })
    .into_response(),
    Ok(Err(err @ ResourceError::Load { .. })) => {
      (StatusCode::UNPROCESSABLE_ENTITY, err.to_string()).into_response()
    }
    Ok(Err(err)) => (StatusCode::NOT_FOUND, err.to_string()).into_response(),
    Err(err) => {
      log::error!(target: "frontbox::console", "Reading an image stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Adds an image to the content folder. The reply to a failure is text for showing to whoever is adding it.
async fn add_content_image(
  Path(name): Path<String>,
  State(hub): State<ConsoleHub>,
  bytes: Bytes,
) -> Response {
  let resources = hub.resources();
  let added = tokio::task::spawn_blocking(move || add_image(&resources, &name, &bytes)).await;
  match added {
    Ok(Ok(())) => StatusCode::CREATED.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Adding an image stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// The name of every sound a scene can play: those in the content folder, and those the app's code added. Music is
/// left out, as a track is never what a scene's sound is.
async fn content_sounds(State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  let names = move || {
    let mut names = resources.names::<Sounds>();
    names.retain(|name| !is_music(name));
    names
  };
  match tokio::task::spawn_blocking(names).await {
    Ok(names) => Json(names).into_response(),
    Err(err) => {
      log::error!(target: "frontbox::console", "Scanning the content folder stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Every font a scene can use: those frontbox comes with, and those in the content folder. Loads any that haven't been.
async fn content_fonts(State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  let fonts = move || {
    let info = |name: String| {
      let font = resources.get::<Fonts>(&name).ok();
      let pixel_size = font.as_ref().and_then(|font| font.pixel_size());
      let cap_height = font
        .zip(pixel_size)
        .and_then(|(font, size)| font.cap_height(size))
        .map(f32::round);
      FontInfo {
        credit: FontCredit::of(&name, &resources),
        name,
        pixel_size,
        cap_height,
      }
    };
    resources
      .names::<Fonts>()
      .into_iter()
      .map(info)
      .collect::<Vec<_>>()
  };
  match tokio::task::spawn_blocking(fonts).await {
    Ok(fonts) => Json(fonts).into_response(),
    Err(err) => {
      log::error!(target: "frontbox::console", "Scanning the content folder stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Adds a font from the BitFontMaker2 gallery, by its id or the link to its page in the body. The reply is the font's
/// name, or to a failure, text for showing to whoever is adding it.
async fn add_font_from_gallery(State(hub): State<ConsoleHub>, typed: String) -> Response {
  let resources = hub.resources();
  match tokio::task::spawn_blocking(move || font_credits::add_from_gallery(&typed, &resources)).await {
    Ok(Ok(name)) => (StatusCode::CREATED, name).into_response(),
    Ok(Err(text)) => (StatusCode::UNPROCESSABLE_ENTITY, text).into_response(),
    Err(err) => {
      log::error!(target: "frontbox::console", "Adding a font from the gallery stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// A font's file, for the console to show text in it: the one in the content folder, read from disk on each request so
/// it can be edited while the machine runs, or else the one the app's code added
async fn content_font(Path(name): Path<String>, State(hub): State<ConsoleHub>) -> Response {
  let bytes = match hub.resources().find::<Fonts>(&name) {
    Ok(Found::File(path)) => match tokio::fs::read(&path).await {
      Ok(bytes) => bytes,
      Err(_) => return StatusCode::NOT_FOUND.into_response(),
    },
    Ok(Found::Added(font)) => font.bytes().to_vec(),
    Err(_) => return StatusCode::NOT_FOUND.into_response(),
  };
  let mime = mime_guess::from_path(&name).first_or_octet_stream();
  ([(header::CONTENT_TYPE, mime.to_string())], bytes).into_response()
}

/// A sound a scene can play: its file in the content folder, read from disk on each request so it can be edited while
/// the machine runs, or else the one the app's code added
async fn content_sound(
  Path(name): Path<String>,
  State(hub): State<ConsoleHub>,
  headers: HeaderMap,
) -> Response {
  match hub.resources().find::<Sounds>(&name) {
    Ok(found) => audio_reply(&name, found, &headers).await,
    Err(_) => StatusCode::NOT_FOUND.into_response(),
  }
}

/// Everything the Resources tab lists, by kind
async fn content_resources(State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  let listing = move || {
    let mut sounds = entries::<Sounds>(&resources);
    sounds.retain(|entry| !is_music(&entry.name));
    ResourceListing {
      scenes: entries::<Scenes>(&resources),
      images: entries::<Images>(&resources),
      fonts: entries::<Fonts>(&resources),
      sounds,
      music: entries::<Music>(&resources),
      palettes: entries::<Palettes>(&resources),
      shape_generators: entries::<ShapeGenerators>(&resources),
      image_generators: entries::<ImageGenerators>(&resources),
    }
  };
  match tokio::task::spawn_blocking(listing).await {
    Ok(listing) => Json(listing).into_response(),
    Err(err) => {
      log::error!(target: "frontbox::console", "Scanning the content folder stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Each of a resource's items, saying which frontbox comes with, which the app's code added, and which of those a file
/// in the content folder replaces
fn entries<R: Resource>(resources: &Resources) -> Vec<ResourceEntry> {
  let added: HashSet<&str> = resources.added::<R>().map(|(name, _)| name).collect();
  let bundled: HashSet<&str> = bundle().added::<R>().map(|(name, _)| name).collect();
  resources
    .names::<R>()
    .into_iter()
    .map(|name| {
      let is_added = added.contains(name.as_str());
      let built_in = is_added && bundled.contains(name.as_str());
      let replaced = is_added && matches!(resources.find::<R>(&name), Ok(Found::File(_)));
      ResourceEntry {
        name,
        built_in,
        from_code: is_added && !built_in,
        replaced,
      }
    })
    .collect()
}

/// What frontbox comes with, as an app adds it, to tell it apart from what the app's own code adds
fn bundle() -> &'static Resources {
  static BUNDLE: OnceLock<Resources> = OnceLock::new();
  BUNDLE.get_or_init(|| {
    let mut bundle = Resources::without_folder();
    frontbox_display::add_bundle(&mut bundle);
    bundle
  })
}

/// Adds a sound or music track to the content folder, by the name it's to have there. One by that name is never
/// replaced. A track isn't analyzed here, which takes a while, so the client asks for that once it's added. The reply to
/// a failure is text for showing to whoever is adding it.
async fn add_content_file(
  Path((kind, name)): Path<(String, String)>,
  State(hub): State<ConsoleHub>,
  bytes: Bytes,
) -> Response {
  let resources = hub.resources();
  let add: fn(&Resources, &str, &[u8]) -> Result<(), ResourceError> = match kind.as_str() {
    "sounds" if !is_music(&name) => |resources, name, bytes| resources.create::<Sounds>(name, bytes),
    "music" => |resources, name, bytes| resources.create::<Music>(name, bytes),
    _ => return StatusCode::NOT_FOUND.into_response(),
  };
  match tokio::task::spawn_blocking(move || add(&resources, &name, &bytes)).await {
    Ok(Ok(())) => StatusCode::CREATED.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Adding a file stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Moves a file in the content folder to another name, into another folder or renamed where it is, of a kind in the
/// Resources tab's listing: a scene, image, font (with its credit), sound, or music track (with its settings and
/// analysis). It keeps its extension, as that says what's in it, and a sound stays out of the music folder and a track
/// in it. The reply to a failure is text for showing to whoever is moving it.
async fn move_content_file(State(hub): State<ConsoleHub>, Json(request): Json<MoveRequest>) -> Response {
  let MoveRequest { kind, from, to } = request;
  let extension = |name: &str| name.rsplit_once('.').map(|(_, extension)| extension.to_lowercase());
  if extension(&from) != extension(&to) {
    return (StatusCode::UNPROCESSABLE_ENTITY, "It has to keep its extension, which says what's in it").into_response();
  }
  let rename: fn(&Resources, &str, &str) -> Result<(), ResourceError> = match kind.as_str() {
    "scenes" => |resources, from, to| resources.rename::<Scenes>(from, to),
    "images" => |resources, from, to| resources.rename::<Images>(from, to),
    "fonts" => |resources, from, to| {
      resources.rename::<Fonts>(from, to)?;
      font_credits::rename_credit(from, to, resources)
    },
    "sounds" if is_music(&to) => {
      return (StatusCode::UNPROCESSABLE_ENTITY, "A sound in the music folder would be a music track; add it as music instead").into_response();
    }
    "sounds" if !is_music(&from) => |resources, from, to| resources.rename::<Sounds>(from, to),
    "music" => |resources, from, to| Music::rename(from, to, resources),
    _ => return StatusCode::NOT_FOUND.into_response(),
  };
  let resources = hub.resources();
  match tokio::task::spawn_blocking(move || rename(&resources, &from, &to)).await {
    Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Moving a file stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Deletes a file from the content folder, of a kind in the Resources tab's listing: an image, font, sound, music track
/// (with its settings), or palette. What's built in or from code isn't a file and stays, so deleting a file that
/// replaces one brings it back. The reply to a failure is text for showing to whoever is deleting it.
async fn delete_content_file(
  Path((kind, name)): Path<(String, String)>,
  State(hub): State<ConsoleHub>,
) -> Response {
  let resources = hub.resources();
  let delete: fn(&Resources, &str) -> Result<(), ResourceError> = match kind.as_str() {
    "images" => |resources, name| resources.delete::<Images>(name),
    "fonts" => |resources, name| {
      resources.delete::<Fonts>(name)?;
      font_credits::delete_credit(name, resources)
    },
    "sounds" if !is_music(&name) => |resources, name| resources.delete::<Sounds>(name),
    "palettes" => |resources, name| resources.delete::<Palettes>(name),
    "music" => |resources, name| Music::delete(name, resources),
    _ => return StatusCode::NOT_FOUND.into_response(),
  };
  match tokio::task::spawn_blocking(move || delete(&resources, &name)).await {
    Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Deleting a file stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Whether a sound's name is in the music folder, which makes it a music track
fn is_music(name: &str) -> bool {
  name
    .strip_prefix(Music::FOLDER)
    .is_some_and(|rest| rest.starts_with('/'))
}

/// A music track's audio: its file in the content folder, read from disk on each request, or else the one code added
async fn content_music(
  Path(name): Path<String>,
  State(hub): State<ConsoleHub>,
  headers: HeaderMap,
) -> Response {
  match hub.resources().find::<Music>(&name) {
    Ok(found) => audio_reply(&name, found, &headers).await,
    Err(_) => StatusCode::NOT_FOUND.into_response(),
  }
}

/// A sound or music track's audio, with only the part a `Range` header asks for when there is one, so a browser can
/// play from partway into a track it hasn't finished downloading. A file is read from disk on each request, only as
/// far as it's asked for.
async fn audio_reply(name: &str, found: Found<Arc<[u8]>>, headers: &HeaderMap) -> Response {
  let mime = mime_guess::from_path(name).first_or_octet_stream().to_string();
  let total = match &found {
    Found::File(path) => match tokio::fs::metadata(path).await {
      Ok(metadata) => metadata.len(),
      Err(_) => return StatusCode::NOT_FOUND.into_response(),
    },
    Found::Added(bytes) => bytes.len() as u64,
  };
  let asked = headers
    .get(header::RANGE)
    .and_then(|value| value.to_str().ok())
    .and_then(|value| ByteRange::parse(value, total));
  let (start, end) = match asked {
    Some(ByteRange::Within(start, end)) => (start, end),
    Some(ByteRange::Past) => {
      return (
        StatusCode::RANGE_NOT_SATISFIABLE,
        [(header::CONTENT_RANGE, format!("bytes */{total}"))],
      )
        .into_response();
    }
    None => (0, total.saturating_sub(1)),
  };
  let length = if total == 0 { 0 } else { end - start + 1 };
  let bytes = match found {
    Found::File(path) => match read_part(&path, start, length).await {
      Ok(bytes) => bytes,
      Err(_) => return StatusCode::NOT_FOUND.into_response(),
    },
    Found::Added(bytes) => bytes[start as usize..(start + length) as usize].to_vec(),
  };
  let mut reply = (
    [
      (header::CONTENT_TYPE, mime),
      (header::ACCEPT_RANGES, "bytes".to_string()),
    ],
    bytes,
  )
    .into_response();
  if asked.is_some() {
    *reply.status_mut() = StatusCode::PARTIAL_CONTENT;
    if let Ok(value) = format!("bytes {start}-{end}/{total}").parse() {
      reply.headers_mut().insert(header::CONTENT_RANGE, value);
    }
  }
  reply
}

/// `length` bytes of the file at `path`, from `start`
async fn read_part(path: &std::path::Path, start: u64, length: u64) -> std::io::Result<Vec<u8>> {
  use tokio::io::{AsyncReadExt, AsyncSeekExt};
  let mut file = tokio::fs::File::open(path).await?;
  file.seek(std::io::SeekFrom::Start(start)).await?;
  let mut bytes = vec![0; length as usize];
  file.read_exact(&mut bytes).await?;
  Ok(bytes)
}

/// The bytes a `Range` header asks for, of a file `total` long
#[derive(Debug, PartialEq)]
enum ByteRange {
  /// From the first to the last, both included
  Within(u64, u64),
  /// Starting past the end, which can't be given
  Past,
}

impl ByteRange {
  /// One range of bytes (`bytes=100-199`, `bytes=100-`, or the last 100 as `bytes=-100`). `None` for anything else, such
  /// as several ranges, which is answered with the whole file as a server may.
  fn parse(value: &str, total: u64) -> Option<Self> {
    let (first, last) = value.strip_prefix("bytes=")?.trim().split_once('-')?;
    if last.contains(',') {
      return None;
    }
    let (start, end) = match (first.trim(), last.trim()) {
      ("", suffix) => {
        let count: u64 = suffix.parse().ok()?;
        (total.saturating_sub(count), total.checked_sub(1)?)
      }
      (start, "") => (start.parse().ok()?, total.saturating_sub(1)),
      (start, end) => (start.parse().ok()?, end.parse::<u64>().ok()?.min(total.saturating_sub(1))),
    };
    if start >= total {
      return Some(Self::Past);
    }
    (start <= end).then_some(Self::Within(start, end))
  }
}

/// A music track's settings, which have nothing in them for one without any. A file of them that can't be read is a
/// failure, replied to with why.
async fn content_track(Path(name): Path<String>, State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  if resources.path::<Music>(&name).is_err() {
    return StatusCode::NOT_FOUND.into_response();
  }
  match tokio::task::spawn_blocking(move || Track::read(&name, &resources)).await {
    Ok(Ok(track)) => Json(Track::clone(&track)).into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Reading a track's settings stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// A music track's analysis, as its file has it, with `X-Analysis-Current` saying whether it's of the track as it is now.
/// One that hasn't been analyzed is not found. An analysis that can't be read is a failure, replied to with why.
async fn content_analysis(Path(name): Path<String>, State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  if resources.path::<Music>(&name).is_err() {
    return StatusCode::NOT_FOUND.into_response();
  }
  match tokio::task::spawn_blocking(move || Music::analysis(&name, &resources)).await {
    Ok(Ok(Some((analysis, current)))) => (
      [
        (header::CONTENT_TYPE, "application/octet-stream".to_string()),
        (HeaderName::from_static(ANALYSIS_CURRENT), current.to_string()),
      ],
      analysis.to_bytes(),
    )
      .into_response(),
    Ok(Ok(None)) => StatusCode::NOT_FOUND.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Reading a track's analysis stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// The header saying whether an analysis is of its track as it is now
const ANALYSIS_CURRENT: &str = "x-analysis-current";

/// Analyzes a music track, writing the analysis beside it, which can take seconds. The reply to a failure is text for
/// showing to whoever asked.
async fn analyze_content_track(Path(name): Path<String>, State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  match tokio::task::spawn_blocking(move || Music::analyze(&name, &resources)).await {
    Ok(Ok(_)) => StatusCode::NO_CONTENT.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Analyzing a track stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Writes a music track's settings. The reply to a failure is text for showing to whoever is saving them.
async fn save_content_track(
  Path(name): Path<String>,
  State(hub): State<ConsoleHub>,
  Json(track): Json<Track>,
) -> Response {
  let resources = hub.resources();
  match tokio::task::spawn_blocking(move || track.write_for(&name, &resources)).await {
    Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Saving a track's settings stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// The shape generators the app has added, by name. They're the app's code, so there are none in the content folder.
async fn content_shape_generators(State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  let generators: Vec<ShapeGeneratorInfo> = resources
    .added::<ShapeGenerators>()
    .map(|(name, generator)| ShapeGeneratorInfo {
      name: name.into(),
      has_path: generator.has_path(),
      draws_lines: draws_lines(generator.as_ref()),
      is_animated: generator.is_animated(),
      settings: setting_infos(generator.settings()),
      handles: generator
        .handles()
        .iter()
        .map(|handle| GeneratorHandleInfo {
          name: handle.name.into(),
          x: handle.x.into(),
          y: handle.y.into(),
        })
        .collect(),
    })
    .collect();
  Json(generators).into_response()
}

/// The image generators the app has added, by name. They're the app's code, so there are none in the content folder.
async fn content_image_generators(State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  let generators: Vec<ImageGeneratorInfo> = resources
    .added::<ImageGenerators>()
    .map(|(name, generator)| ImageGeneratorInfo {
      name: name.into(),
      is_animated: generator.is_animated(),
      size: default_size(generator.as_ref()),
      settings: setting_infos(generator.settings()),
    })
    .collect();
  Json(generators).into_response()
}

/// Whether a shape generator makes lines with every setting at its default, which it's asked to make to find out
fn draws_lines(generator: &dyn ShapeGenerator) -> bool {
  let settings = generator.settings();
  let defaults: Vec<f32> = settings.iter().map(|setting| setting.default).collect();
  generator
    .generate(&GeneratorFrame::new(0.0, 0, 0, settings, &defaults))
    .is_open()
}

/// How big an image generator's image is with every setting at its default, which it's asked to make to find out
fn default_size(generator: &dyn ImageGenerator) -> (u32, u32) {
  let settings = generator.settings();
  let defaults: Vec<f32> = settings.iter().map(|setting| setting.default).collect();
  generator
    .generate(&GeneratorFrame::new(0.0, 0, 0, settings, &defaults))
    .dimensions()
}

/// A generator's settings, as an editor is told of them
fn setting_infos(settings: &[GeneratorSetting]) -> Vec<GeneratorSettingInfo> {
  settings
    .iter()
    .map(|setting| GeneratorSettingInfo {
      name: setting.name.into(),
      default: setting.default,
      range: setting.range,
    })
    .collect()
}

/// The name of every scene in the content folder. An app without one has none.
async fn content_scenes(State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  match tokio::task::spawn_blocking(move || resources.names::<Scenes>()).await {
    Ok(names) => Json(names).into_response(),
    Err(err) => {
      log::error!(target: "frontbox::console", "Scanning the content folder stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// A scene's file as RON, read from disk on each request so it can be edited while the machine runs. The reply to a
/// failure is text for showing to whoever is opening it.
async fn content_scene(Path(name): Path<String>, State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  match tokio::task::spawn_blocking(move || resources.get::<Scenes>(&name)).await {
    Ok(Ok(ron)) => ron.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Reading a scene stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Adds a scene to the content folder. The reply is the file as it's been written, or text for showing to whoever is
/// adding it.
async fn add_content_scene(
  hub: State<ConsoleHub>,
  name: Path<String>,
  source: Json<SceneSource>,
) -> Response {
  write_scene(
    hub,
    name,
    source,
    StatusCode::CREATED,
    Resources::create::<Scenes>,
  )
  .await
}

/// Saves a scene over the one in the content folder. Replies as `add_content_scene` does.
async fn save_content_scene(
  hub: State<ConsoleHub>,
  name: Path<String>,
  source: Json<SceneSource>,
) -> Response {
  write_scene(hub, name, source, StatusCode::OK, Resources::save::<Scenes>).await
}

/// Removes a scene from the content folder. The reply to a failure is text for showing to whoever is deleting it.
async fn delete_content_scene(Path(name): Path<String>, State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  match tokio::task::spawn_blocking(move || resources.delete::<Scenes>(&name)).await {
    Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Deleting a scene stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

async fn write_scene(
  State(hub): State<ConsoleHub>,
  Path(name): Path<String>,
  Json(source): Json<SceneSource>,
  written: StatusCode,
  write: fn(&Resources, &str, &[u8]) -> Result<(), ResourceError>,
) -> Response {
  let resources = hub.resources();
  let ron = match scene_file(source) {
    Ok(ron) => ron,
    Err(err) => return (StatusCode::UNPROCESSABLE_ENTITY, err).into_response(),
  };
  match tokio::task::spawn_blocking(move || write(&resources, &name, ron.as_bytes()).map(|()| ron))
    .await
  {
    Ok(Ok(ron)) => (written, ron).into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Writing a scene stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Every palette, with its colors: the game's, those in the content folder, and those the app's code added
async fn content_palettes(State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  let palettes = move || {
    let info = |name: String| match resources.get::<Palettes>(&name) {
      Ok(palette) => PaletteInfo {
        name,
        colors: palette
          .colors
          .iter()
          .map(|[r, g, b]| format!("{r:02x}{g:02x}{b:02x}"))
          .collect(),
        title: palette.name.clone(),
        author: palette.author.clone(),
        error: None,
      },
      Err(err) => PaletteInfo {
        name,
        colors: Vec::new(),
        title: None,
        author: None,
        error: Some(err.to_string()),
      },
    };
    PaletteList {
      game: GAME_PALETTE.into(),
      game_from_code: matches!(
        resources.find::<Palettes>(GAME_PALETTE),
        Ok(Found::Added(_))
      ),
      palettes: resources
        .names::<Palettes>()
        .into_iter()
        .map(info)
        .collect(),
    }
  };
  match tokio::task::spawn_blocking(palettes).await {
    Ok(palettes) => Json(palettes).into_response(),
    Err(err) => {
      log::error!(target: "frontbox::console", "Scanning the content folder stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Saves a palette to the content folder, replacing any by that name. The body is a `.hex` file, which has to read.
/// It's written one `rrggbb` a line, as Lospec's are, after its name and author. The reply to a failure is text for
/// showing to whoever saved it.
async fn save_content_palette(
  Path(name): Path<String>,
  State(hub): State<ConsoleHub>,
  bytes: Bytes,
) -> Response {
  let resources = hub.resources();
  let save = move || {
    resources.path::<Palettes>(&name)?;
    let palette = Palettes::load(&name, bytes.to_vec()).map_err(|error| ResourceError::Load {
      resource: Palettes::NAME,
      name: name.clone(),
      error,
    })?;
    resources.save::<Palettes>(&name, palette.file().as_bytes())
  };
  match tokio::task::spawn_blocking(save).await {
    Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Saving a palette stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Removes a palette from the content folder. The reply to a failure is text for showing to whoever deleted it.
async fn delete_content_palette(
  Path(name): Path<String>,
  State(hub): State<ConsoleHub>,
) -> Response {
  let resources = hub.resources();
  match tokio::task::spawn_blocking(move || resources.delete::<Palettes>(&name)).await {
    Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Deleting a palette stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Every macro in the content folder, with what its file says
async fn content_macros(State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  let macros = move || {
    resources
      .names::<Macros>()
      .into_iter()
      .map(|name| match resources.get::<Macros>(&name) {
        Ok(definition) => MacroInfo {
          name,
          definition: Some(Macro::clone(&definition)),
          error: None,
        },
        Err(err) => MacroInfo {
          name,
          definition: None,
          error: Some(err.to_string()),
        },
      })
      .collect::<Vec<_>>()
  };
  match tokio::task::spawn_blocking(macros).await {
    Ok(macros) => Json(macros).into_response(),
    Err(err) => {
      log::error!(target: "frontbox::console", "Scanning the content folder stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Saves a macro to the content folder as RON, replacing any by that name. The reply to a failure is text for showing
/// to whoever saved it.
async fn save_content_macro(
  Path(name): Path<String>,
  State(hub): State<ConsoleHub>,
  Json(definition): Json<Macro>,
) -> Response {
  let resources = hub.resources();
  let save = move || {
    let file = definition.file().map_err(|error| ResourceError::Load {
      resource: Macros::NAME,
      name: name.clone(),
      error,
    })?;
    resources.save::<Macros>(&name, file.as_bytes())
  };
  match tokio::task::spawn_blocking(save).await {
    Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Saving a macro stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Removes a macro from the content folder. The reply to a failure is text for showing to whoever deleted it.
async fn delete_content_macro(Path(name): Path<String>, State(hub): State<ConsoleHub>) -> Response {
  let resources = hub.resources();
  match tokio::task::spawn_blocking(move || resources.delete::<Macros>(&name)).await {
    Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
    Ok(Err(err)) => resources_failure(err),
    Err(err) => {
      log::error!(target: "frontbox::console", "Deleting a macro stopped: {err}");
      StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
  }
}

/// Adds a new image to the content folder, which has to decode. One that's there is never replaced.
fn add_image(resources: &Resources, name: &str, bytes: &[u8]) -> Result<(), ResourceError> {
  resources.path::<Images>(name)?;
  Images::load(name, bytes.to_vec()).map_err(|error| ResourceError::Load {
    resource: Images::NAME,
    name: name.into(),
    error,
  })?;
  resources.create::<Images>(name, bytes)
}

/// The reply to something in the resources that couldn't be read or written, as text for showing to whoever asked
fn resources_failure(err: ResourceError) -> Response {
  let status = match err {
    ResourceError::Missing { .. } => StatusCode::NOT_FOUND,
    ResourceError::Taken { .. } | ResourceError::NoFolder { .. } => StatusCode::CONFLICT,
    ResourceError::Read { .. } | ResourceError::Write { .. } | ResourceError::Delete { .. } => {
      StatusCode::INTERNAL_SERVER_ERROR
    }
    ResourceError::BadName { .. } | ResourceError::Load { .. } | ResourceError::NotAdded { .. } => {
      StatusCode::UNPROCESSABLE_ENTITY
    }
  };
  (status, err.to_string()).into_response()
}

async fn static_handler(uri: Uri) -> Response {
  let path = uri.path().trim_start_matches('/');
  let path = if path.is_empty() { "index.html" } else { path };

  match Assets::get(path).or_else(|| Assets::get("index.html")) {
    Some(file) => (
      [(header::CONTENT_TYPE, file.metadata.mimetype().to_string())],
      file.data,
    )
      .into_response(),
    None => (
      StatusCode::NOT_FOUND,
      "Web console has not been built. Run `npm run build` in frontbox-console/web.",
    )
      .into_response(),
  }
}

/// Switches a client has set away from their initial state (open for a switch with none), and whether it's trying a
/// palette. When its session ends they're put back, so a closed tab can't leave a switch held or a palette forced.
struct HeldByClient {
  hub: ConsoleHub,
  held: HashSet<usize>,
  trying_palette: bool,
}

impl HeldByClient {
  fn new(hub: ConsoleHub) -> Self {
    Self {
      hub,
      held: HashSet::new(),
      trying_palette: false,
    }
  }

  fn handle(&mut self, message: ClientMessage) {
    match message {
      ClientMessage::SetSwitch { switch_id, closed } => {
        if closed == self.hub.initially_closed(switch_id) {
          self.held.remove(&switch_id);
        } else {
          self.held.insert(switch_id);
        }
        self.hub.set_switch(switch_id, closed);
      }
      ClientMessage::SetConfig { key, value } => self.hub.set_config(key, value),
      ClientMessage::ClearHistory => self.hub.clear_history(),
      ClientMessage::SetClearOnGameStart { clear } => self.hub.set_clear_on_game_start(clear),
      ClientMessage::PlaySound {
        sound,
        volume,
        skip,
        length,
        volumes,
      } => self.hub.play_sound(SoundPreviewRequested {
        sound,
        volume,
        skip,
        length,
        volumes,
      }),
      ClientMessage::AuditionMusic { track, from } => self.hub.audition_music(Some(MusicAuditionRequested { track, from })),
      ClientMessage::EndAudition => self.hub.audition_music(None),
      ClientMessage::ReadPowerFilters => self.hub.read_power_filters(),
      ClientMessage::ClearMachinePreview => self.hub.clear_machine_preview(),
      ClientMessage::TryPalette { colors } => {
        self.trying_palette = colors.is_some();
        try_hex_palette(colors);
      }
      // macros play on the machine, so they carry on once the client goes
      ClientMessage::PlayMacro { name } => self.hub.tell_macro_player(PlayerInput::Play(name)),
      ClientMessage::StopMacros => self.hub.tell_macro_player(PlayerInput::Stop),
      // replied to by the session, which has the socket
      ClientMessage::QueryMetrics
      | ClientMessage::QueryMetricBars { .. }
      | ClientMessage::ShowOnMachine { .. }
      | ClientMessage::RenderScene { .. }
      | ClientMessage::RenderClip { .. } => {}
    }
  }
}

impl Drop for HeldByClient {
  fn drop(&mut self) {
    for switch_id in self.held.drain() {
      self
        .hub
        .set_switch(switch_id, self.hub.initially_closed(switch_id));
    }
    if self.trying_palette {
      frontbox_scene::try_palette(None);
    }
  }
}

/// Forces `colors`, each `rrggbb`, in place of the game's palette, or the game's again with none
fn try_hex_palette(colors: Option<Vec<String>>) {
  let palette = colors
    .map(|colors| {
      Palette::parse(&colors.join(
        "
",
      ))
    })
    .transpose();
  match palette {
    Ok(palette) => frontbox_scene::try_palette(palette.map(Arc::new)),
    Err(error) => {
      log::warn!(target: "frontbox::palette", "🎨 The palette tried can't be forced: {error}")
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_range_header_asks_for_one_range_of_bytes() {
    let parse = |value| ByteRange::parse(value, 1000);
    assert_eq!(parse("bytes=100-199"), Some(ByteRange::Within(100, 199)));
    assert_eq!(parse("bytes=900-"), Some(ByteRange::Within(900, 999)));
    assert_eq!(parse("bytes=-100"), Some(ByteRange::Within(900, 999)));
    // past the end is cut to it, and starting past it can't be given
    assert_eq!(parse("bytes=950-2000"), Some(ByteRange::Within(950, 999)));
    assert_eq!(parse("bytes=1000-"), Some(ByteRange::Past));
    // what isn't one range is answered with the whole file
    assert_eq!(parse("bytes=0-1,5-9"), None);
    assert_eq!(parse("items=0-1"), None);
    assert_eq!(parse("bytes=9-1"), None);
  }
}
