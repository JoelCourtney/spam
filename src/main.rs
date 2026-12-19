mod story;

use crate::story::{md_to_text, remove_trailing_image, text_to_md, Story};
use actix_web::dev::Service;
use actix_web::{get, post, web, App, HttpResponse, HttpServer, Responder};
use actix_web_static_files::ResourceFiles;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Serializes read-modify-write cycles on linked markdown files.
static MD_LOCK: Mutex<()> = Mutex::new(());

include!(concat!(env!("OUT_DIR"), "/generated.rs"));

/// The data directory: from the SPAM_DIR env var at startup, or set once from the web UI.
static SPAM_DIR: OnceLock<String> = OnceLock::new();

fn spam_dir() -> &'static str {
    SPAM_DIR.get().expect("SPAM_DIR has not been set")
}

/// Sets SPAM_DIR for the rest of the server's lifetime and loads its `.env`.
fn init_spam_dir(dir: String) -> Result<(), String> {
    SPAM_DIR
        .set(dir)
        .map_err(|_| "SPAM_DIR is already set".to_string())?;
    println!("Serving from {}", spam_dir());
    dotenv::from_path(format!("{}/.env", spam_dir())).ok();
    Ok(())
}

fn stories_dir() -> String {
    format!("{}/stories", spam_dir())
}

/// Normalizes user input for a path relative to $HOME (strips `~/` and trailing `/`).
fn normalize_home_input(input: &str) -> String {
    input
        .trim()
        .trim_start_matches("~/")
        .trim_end_matches('/')
        .to_string()
}

/// Resolves a path relative to the user's home directory.
/// Rejects absolute paths and `..` components.
fn resolve_home_path(rel: &str) -> Result<PathBuf, String> {
    let p = Path::new(rel);
    if rel.is_empty()
        || !p
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!("invalid path: {rel}"));
    }
    let home = std::env::var("HOME").map_err(|_| "HOME is not set".to_string())?;
    Ok(Path::new(&home).join(p))
}

/// Resolves a linked markdown path (relative to $HOME); must be a .md file.
fn resolve_md_path(rel: &str) -> Result<PathBuf, String> {
    let full = resolve_home_path(rel)?;
    if !Path::new(rel)
        .extension()
        .map(|e| e.eq_ignore_ascii_case("md"))
        .unwrap_or(false)
    {
        return Err(format!("not a markdown file: {rel}"));
    }
    Ok(full)
}

fn assets_dir() -> String {
    format!("{}/assets", stories_dir())
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    dotenv::dotenv().ok();

    let port = 8080;

    println!("Listening on port {port}");
    match std::env::var("SPAM_DIR") {
        Ok(dir) => init_spam_dir(dir).unwrap(),
        Err(_) => println!("SPAM_DIR is not set; set it from the web UI"),
    }

    HttpServer::new(move || {
        let generated = generate();
        App::new()
            .app_data(web::PayloadConfig::new(50 * 1024 * 1024))
            .service(
                web::scope("/api")
                    .wrap_fn(|req, srv| {
                        // Everything but the spam_dir endpoints needs SPAM_DIR to be set.
                        let ready =
                            SPAM_DIR.get().is_some() || req.path().starts_with("/api/spam_dir");
                        let fut = ready.then(|| srv.call(req));
                        async move {
                            match fut {
                                Some(fut) => fut.await,
                                None => Err(actix_web::error::ErrorServiceUnavailable(
                                    "SPAM_DIR has not been set",
                                )),
                            }
                        }
                    })
                    .service(get_spam_dir)
                    .service(set_spam_dir)
                    .service(list)
                    .service(read)
                    .service(write)
                    .service(rename)
                    .service(new)
                    .service(new_obsidian)
                    .service(set_assets_path)
                    .service(delete)
                    .service(key)
                    .service(prompt)
                    .service(upload)
                    .service(list_assets)
                    .service(get_asset)
                    .service(delete_asset),
            )
            .service(ResourceFiles::new("/", generated))
    })
    .bind(("0.0.0.0", port))?
    .run()
    .await
}

/// Responds with the current SPAM_DIR, or null if it hasn't been set yet.
#[post("/spam_dir")]
async fn get_spam_dir() -> impl Responder {
    web::Json(SPAM_DIR.get())
}

/// Sets SPAM_DIR (given relative to $HOME) if it wasn't provided as an environment variable.
/// Can only be done once.
#[post("/spam_dir/set")]
async fn set_spam_dir(body: web::Json<String>) -> impl Responder {
    let rel = normalize_home_input(&body.0);
    let dir = match resolve_home_path(&rel).map(std::fs::canonicalize) {
        Ok(Ok(d)) if d.is_dir() => d,
        Err(e) => return HttpResponse::BadRequest().body(e),
        _ => return HttpResponse::NotFound().body(format!("directory not found: ~/{rel}")),
    };
    if !dir.join("stories").is_dir() {
        return HttpResponse::BadRequest()
            .body(format!("{} has no stories/ directory", dir.display()));
    }
    let Some(dir) = dir.to_str() else {
        return HttpResponse::BadRequest().body("path is not valid UTF-8");
    };
    match init_spam_dir(dir.to_string()) {
        Ok(()) => HttpResponse::Ok().json(dir),
        Err(e) => HttpResponse::Conflict().body(e),
    }
}

#[post("/list")]
async fn list() -> impl Responder {
    let paths = std::fs::read_dir(stories_dir()).expect("could not find directory ./stories");

    let mut dir_entries = paths
        .into_iter()
        .map(|f| f.unwrap())
        .filter(|e| {
            e.file_name()
                .into_string()
                .map(|n| n.ends_with(".json"))
                .unwrap_or(false)
        })
        .collect::<Vec<_>>();

    dir_entries.sort_by_key(|d| d.metadata().unwrap().modified().unwrap());
    dir_entries.reverse();

    let result = dir_entries
        .into_iter()
        .map(|e| e.file_name().into_string().unwrap().replace(".json", ""))
        .collect::<Vec<_>>();

    web::Json(result)
}

#[post("/read")]
async fn read(name: web::Json<String>) -> impl Responder {
    match read_story(&name.0) {
        Ok(story) => HttpResponse::Ok().json(story),
        Err(e) => HttpResponse::InternalServerError().body(e),
    }
}

#[post("/write")]
async fn write(body: web::Json<Story>) -> impl Responder {
    let story = body.0;
    match write_story(&story.title.clone(), story) {
        Ok(()) => HttpResponse::Ok().finish(),
        Err(e) => HttpResponse::InternalServerError().body(e),
    }
}

#[derive(Deserialize, Serialize, Default)]
struct RenamePayload {
    from: String,
    to: String,
}

#[post("/rename")]
async fn rename(body: web::Json<RenamePayload>) -> impl Responder {
    rename_story(&body.from, &body.to);

    HttpResponse::Ok().await
}

#[post("/new")]
async fn new(body: web::Json<String>) -> impl Responder {
    let name = body.0;
    save_story_file(&name.clone(), &Story::new(name));
    HttpResponse::Ok().await
}

/// Creates a story linked to an existing obsidian markdown file.
/// Body is the path to the file relative to $HOME; responds with the new story's title.
#[post("/new_obsidian")]
async fn new_obsidian(body: web::Json<String>) -> impl Responder {
    let rel = normalize_home_input(&body.0);
    let full = match resolve_md_path(&rel) {
        Ok(p) => p,
        Err(e) => return HttpResponse::BadRequest().body(e),
    };
    if !full.is_file() {
        return HttpResponse::NotFound().body(format!("file not found: ~/{rel}"));
    }
    let title = full
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string();
    if !is_safe_component(&title) {
        return HttpResponse::BadRequest().body(format!("invalid title: {title}"));
    }
    if Path::new(&format!("{}/{title}.json", stories_dir())).exists() {
        return HttpResponse::Conflict().body(format!("a story named \"{title}\" already exists"));
    }
    let mut story = Story::new_linked(title.clone(), rel);
    if let Err(e) = load_linked_text(&mut story) {
        return HttpResponse::InternalServerError().body(e);
    }
    save_story_file(&title, &story);
    HttpResponse::Ok().json(title)
}

#[derive(Deserialize)]
struct AssetsPathPayload {
    title: String,
    assets_path: String,
}

/// Sets the image directory (relative to $HOME) of an obsidian-linked story.
/// Responds with the normalized path.
#[post("/assets_path")]
async fn set_assets_path(body: web::Json<AssetsPathPayload>) -> impl Responder {
    let rel = normalize_home_input(&body.assets_path);
    let full = match resolve_home_path(&rel) {
        Ok(p) => p,
        Err(e) => return HttpResponse::BadRequest().body(e),
    };
    if !full.is_dir() {
        return HttpResponse::NotFound().body(format!("directory not found: ~/{rel}"));
    }
    let mut story = match try_load_story_file(&body.title) {
        Ok(s) => s,
        Err(e) => return HttpResponse::NotFound().body(e),
    };
    if story.path.is_none() {
        return HttpResponse::BadRequest().body("story is not linked to obsidian");
    }
    story.assets_path = Some(rel.clone());
    save_story_file(&body.title, &story);
    HttpResponse::Ok().json(rel)
}

#[post("/delete")]
async fn delete(body: web::Json<String>) -> impl Responder {
    let name = body.0;
    delete_story(&name);
    HttpResponse::Ok().await
}

#[post("/key")]
async fn key() -> impl Responder {
    web::Json(std::env::var("OPENROUTER_API_KEY").unwrap())
}

#[post("/prompt")]
async fn prompt() -> impl Responder {
    std::fs::read_to_string(format!("{}/prompt.txt", spam_dir())).unwrap()
}

fn is_safe_component(s: &str) -> bool {
    !s.is_empty() && !s.contains('/') && !s.contains('\\') && s != "." && s != ".."
}

/// Where a story's images live on disk.
struct StoryAssets {
    dir: PathBuf,
    /// The linked markdown file, for obsidian stories.
    md: Option<PathBuf>,
}

fn story_assets(story: &str) -> Result<StoryAssets, HttpResponse> {
    if !is_safe_component(story) {
        return Err(HttpResponse::BadRequest().body("invalid path component"));
    }
    let linked = match try_load_story_file(story) {
        Ok(s) => s.path.map(|p| (p, s.assets_path)),
        Err(_) => None,
    };
    match linked {
        None => Ok(StoryAssets {
            dir: Path::new(&assets_dir()).join(story),
            md: None,
        }),
        Some((_, None)) => {
            Err(HttpResponse::BadRequest().body("set an assets path for this story first"))
        }
        Some((md, Some(assets))) => {
            let md = resolve_md_path(&md).map_err(|e| HttpResponse::BadRequest().body(e))?;
            let dir = resolve_home_path(&assets).map_err(|e| HttpResponse::BadRequest().body(e))?;
            Ok(StoryAssets { dir, md: Some(md) })
        }
    }
}

#[post("/upload/{story}/{filename}")]
async fn upload(path: web::Path<(String, String)>, body: web::Bytes) -> impl Responder {
    let (story, filename) = path.into_inner();
    if !is_safe_component(&filename) {
        return HttpResponse::BadRequest().body("invalid path component");
    }
    let assets = match story_assets(&story) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let file_path = assets.dir.join(&filename);
    if assets.md.is_some() {
        // Obsidian asset folders are shared between notes; never clobber an existing file.
        if file_path.exists() {
            return HttpResponse::Conflict().body(format!("{filename} already exists"));
        }
    } else if let Err(e) = std::fs::create_dir_all(&assets.dir) {
        return HttpResponse::InternalServerError().body(format!("mkdir failed: {e}"));
    }
    if let Err(e) = std::fs::write(&file_path, &body) {
        return HttpResponse::InternalServerError().body(format!("write failed: {e}"));
    }
    if let Some(md) = &assets.md {
        let _guard = MD_LOCK.lock().unwrap();
        let result = std::fs::read_to_string(md)
            .and_then(|existing| std::fs::write(md, format!("{existing}\n![[{filename}]]")));
        if let Err(e) = result {
            return HttpResponse::InternalServerError()
                .body(format!("could not update {}: {e}", md.display()));
        }
    }
    HttpResponse::Ok().finish()
}

#[post("/assets/list")]
async fn list_assets(body: web::Json<String>) -> impl Responder {
    let empty: Vec<String> = vec![];
    let assets = match story_assets(&body.0) {
        Ok(a) => a,
        Err(_) => return HttpResponse::BadRequest().json(empty),
    };
    let entries = match std::fs::read_dir(&assets.dir) {
        Ok(e) => e,
        Err(_) => return HttpResponse::Ok().json(empty),
    };
    let mut result: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().ok().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    result.sort();
    HttpResponse::Ok().json(result)
}

fn image_mime(filename: &str) -> &'static str {
    let lower = filename.to_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else if lower.ends_with(".avif") {
        "image/avif"
    } else if lower.ends_with(".bmp") {
        "image/bmp"
    } else {
        "application/octet-stream"
    }
}

#[get("/assets/{story}/{filename}")]
async fn get_asset(path: web::Path<(String, String)>) -> impl Responder {
    let (story, filename) = path.into_inner();
    if !is_safe_component(&filename) {
        return HttpResponse::BadRequest().finish();
    }
    let assets = match story_assets(&story) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match std::fs::read(assets.dir.join(&filename)) {
        Ok(bytes) => HttpResponse::Ok()
            .content_type(image_mime(&filename))
            .body(bytes),
        Err(_) => HttpResponse::NotFound().finish(),
    }
}

/// Deletes an image. For obsidian-linked stories the file is left in the (shared) assets
/// folder and only its embed is removed from the end of the markdown file.
#[post("/assets/delete/{story}/{filename}")]
async fn delete_asset(path: web::Path<(String, String)>) -> impl Responder {
    let (story, filename) = path.into_inner();
    if !is_safe_component(&filename) {
        return HttpResponse::BadRequest().finish();
    }
    let assets = match story_assets(&story) {
        Ok(a) => a,
        Err(r) => return r,
    };
    if let Some(md) = &assets.md {
        let _guard = MD_LOCK.lock().unwrap();
        let existing = match std::fs::read_to_string(md) {
            Ok(s) => s,
            Err(e) => return HttpResponse::InternalServerError().body(format!("read failed: {e}")),
        };
        if let Some(updated) = remove_trailing_image(&existing, &filename) {
            if let Err(e) = std::fs::write(md, updated) {
                return HttpResponse::InternalServerError().body(format!("write failed: {e}"));
            }
        }
        return HttpResponse::Ok().finish();
    }
    match std::fs::remove_file(assets.dir.join(&filename)) {
        Ok(_) => HttpResponse::Ok().finish(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => HttpResponse::NotFound().finish(),
        Err(e) => HttpResponse::InternalServerError().body(format!("delete failed: {e}")),
    }
}

/// Reads the raw story json, without resolving a linked markdown file.
fn try_load_story_file(name: &str) -> Result<Story, String> {
    let path = format!("{}/{name}.json", stories_dir());
    let json =
        std::fs::read_to_string(&path).map_err(|_| format!("could not find file: {path}"))?;
    serde_json::from_str::<Story>(&json).map_err(|e| format!("invalid story file {path}: {e}"))
}

fn load_story_file(name: &str) -> Story {
    try_load_story_file(name).unwrap()
}

/// Loads the text of a linked story from its markdown file (without frontmatter or the
/// trailing image embeds) and syncs `story.images` with the trailing embeds: images no
/// longer embedded are dropped, newly embedded ones are appended. The relative order of
/// images already in the list is kept. Returns whether `story.images` changed.
fn load_linked_text(story: &mut Story) -> Result<bool, String> {
    let Some(rel) = &story.path else {
        return Ok(false);
    };
    let md_path = resolve_md_path(rel)?;
    let md = std::fs::read_to_string(&md_path)
        .map_err(|e| format!("could not read {}: {e}", md_path.display()))?;
    let (text, images) = md_to_text(&md);
    story.text = text;
    let mut synced: Vec<String> = story
        .images
        .iter()
        .filter(|i| images.contains(i))
        .cloned()
        .collect();
    for image in images {
        if !synced.contains(&image) {
            synced.push(image);
        }
    }
    let changed = synced != story.images;
    story.images = synced;
    Ok(changed)
}

/// Writes the raw story json. Linked stories don't store their text in the json.
fn save_story_file(name: &str, story: &Story) {
    let path = format!("{}/{name}.json", stories_dir());
    let mut value = serde_json::to_value(story).unwrap();
    if story.path.is_some() {
        value.as_object_mut().unwrap().remove("text");
    }
    std::fs::write(path, serde_json::to_string(&value).unwrap()).unwrap();
}

/// Reads a story, loading its text from the linked markdown file if it has one.
/// Frontmatter and trailing image embeds are stripped so they aren't shown in the editor
/// or sent to the model; the images list is synced with the embeds.
fn read_story(name: &str) -> Result<Story, String> {
    let mut story = try_load_story_file(name)?;
    if load_linked_text(&mut story)? {
        save_story_file(name, &story);
    }
    Ok(story)
}

/// Writes a story, writing its text to the linked markdown file if it has one.
/// Any frontmatter currently in the markdown file is preserved.
fn write_story(name: &str, mut story: Story) -> Result<(), String> {
    // The link fields are owned by the server; don't let a stale client copy change them.
    if let Ok(on_disk) = try_load_story_file(name) {
        story.path = on_disk.path;
        story.assets_path = on_disk.assets_path;
    }
    if let Some(rel) = &story.path {
        let md_path = resolve_md_path(rel)?;
        let _guard = MD_LOCK.lock().unwrap();
        let existing = std::fs::read_to_string(&md_path).unwrap_or_default();
        std::fs::write(&md_path, text_to_md(&existing, &story.text))
            .map_err(|e| format!("could not write {}: {e}", md_path.display()))?;
    }
    save_story_file(name, &story);
    Ok(())
}

fn rename_story(from: &str, to: &str) {
    let mut story = load_story_file(from);
    story.title = to.to_string();
    save_story_file(to, &story);

    let path = format!("{}/{from}.json", stories_dir());
    std::fs::remove_file(path).unwrap();

    let from_assets = format!("{}/{from}", assets_dir());
    let to_assets = format!("{}/{to}", assets_dir());
    if std::path::Path::new(&from_assets).exists() {
        std::fs::rename(&from_assets, &to_assets).unwrap();
    }
}

fn delete_story(name: &str) {
    let path = format!("{}/{name}.json", stories_dir());
    std::fs::remove_file(path).unwrap();

    let story_assets = format!("{}/{name}", assets_dir());
    if std::path::Path::new(&story_assets).exists() {
        std::fs::remove_dir_all(&story_assets).unwrap();
    }
}
