mod androidtv;
mod boxfr;
mod coffre;
mod detect;
mod extra;
mod http;
mod keys;
mod legacy;
mod lg;
mod net;
mod panasonic;
mod samsung;
mod sony;
mod ssdp;
mod store;
mod update;
mod wol;

use serde_json::{json, Value};
use std::sync::Mutex;
use store::{valider_ip, Store, Tv};
use tauri::{AppHandle, Manager, State};

type St<'a> = State<'a, Mutex<Store>>;

/// Profil envoyé depuis le téléphone (infrarouge ou Bluetooth), jamais par le réseau.
fn is_local(b: &str) -> bool { b == "bt" || is_ir(b) }

/// Marques infrarouge (`ir_<marque>`, codes dans src/ir-db.js) : l'émission se fait côté téléphone, pas ici.
fn is_ir(b: &str) -> bool {
    b.strip_prefix("ir_").is_some_and(|m| !m.is_empty() && m.len() <= 30 && m.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
}

/// Marque réseau d'un profil : `ir_samsung` + IP renseignée -> `samsung` (applis et touches Wi-Fi en complément de l'infrarouge).
fn base(b: &str) -> &str { b.strip_prefix("ir_").unwrap_or(b) }

/// IP d'un profil : obligatoire en Wi-Fi, facultative en infrarouge (applis), absente en Bluetooth.
fn ip_profil(brand: &str, ip: &str) -> Result<String, String> {
    if brand == "bt" || (is_ir(brand) && ip.trim().is_empty()) { return Ok(String::new()); }
    if !is_ir(brand) { brand_idx(brand)?; }
    Ok(valider_ip(ip)?.to_string())
}

/// Marque infrarouge ajoutée à un profil : vide = aucune, sinon `ir_<marque>` valide.
fn ir_valide(b: Option<String>) -> Result<Option<String>, String> {
    match b.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) { None => Ok(None), Some(s) if is_ir(&s) => Ok(Some(s)), Some(_) => Err("marque infrarouge invalide".into()) }
}

fn brand_idx(b: &str) -> Result<usize, String> {
    keys::BRANDS.iter().position(|x| *x == b).ok_or_else(|| "marque non gérée".to_string())
}

/// Index de marque utilisable en Wi-Fi : profil Wi-Fi, ou profil infrarouge ayant une IP.
fn wifi_idx(t: &Tv) -> Result<usize, String> {
    if t.brand == "bt" || (is_ir(&t.brand) && t.ip.is_empty()) { return Err("pas de Wi-Fi".into()); }
    brand_idx(base(&t.brand))
}

/// Jamais le jeton ni la clé vers l'interface.
fn vue(t: &Tv) -> Value {
    json!({"id":t.id,"name":t.name,"brand":t.brand,"ip":t.ip,"paired":t.token.is_some(),"ir":is_local(&t.brand),"wol":t.mac.is_some(),"mac":t.mac,"power":t.power,"irBrand":t.ir_brand,"bt":t.bt || t.brand == "bt","keys":wifi_idx(t).map(keys::supported).unwrap_or_default(),"apps":wifi_idx(t).is_ok_and(|b| matches!(b, 0 | 1 | 3 | 10))})
}

#[cfg(test)]
mod tests {
    #[test]
    fn marques_ir() {
        assert!(super::is_ir("ir_samsung") && super::is_ir("ir_lg") && super::is_ir("ir_continentaledison"));
        assert!(super::is_local("bt") && super::is_local("ir_lg") && !super::is_local("btx") && !super::is_local("lg"));
        assert!(!super::is_ir("samsung") && !super::is_ir("ir_") && !super::is_ir("ir_Sam sung") && !super::is_ir("ir_../x"));
    }
}

#[tauri::command]
fn list_tvs(st: St) -> Vec<Value> { st.lock().unwrap().tvs.iter().map(vue).collect() }

#[tauri::command]
fn add_tv(st: St, name: String, brand: String, ip: String, secret: Option<String>, mac: Option<String>, power: Option<String>, ir_brand: Option<String>, bt: Option<bool>) -> Result<Value, String> {
    let ir_brand = ir_valide(ir_brand)?;
    let ip = ip_profil(&brand, &ip)?;
    let name = name.trim().chars().take(40).collect::<String>();
    if name.is_empty() { return Err("nom requis".into()); }
    let mac = mac.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
    if let Some(m) = &mac { wol::parse_mac(m)?; }
    let power = store::power_valide(power)?;
    let token = secret.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_millis().to_string();
    let tv = Tv { id, name, brand, ip, token, mac, power, ir_brand, bt: bt.unwrap_or(false) };
    let mut s = st.lock().unwrap();
    s.tvs.push(tv.clone());
    s.save()?;
    Ok(vue(&tv))
}

/// Modifie un profil existant (nom, marque, IP, MAC, clé). Le jeton d'appairage est gardé
/// sauf si la marque change ou si une nouvelle clé est fournie.
#[tauri::command]
fn update_tv(st: St, id: String, name: String, brand: String, ip: String, secret: Option<String>, mac: Option<String>, power: Option<String>, ir_brand: Option<String>, bt: Option<bool>) -> Result<Value, String> {
    let ir_brand = ir_valide(ir_brand)?;
    let ip = ip_profil(&brand, &ip)?;
    let name = name.trim().chars().take(40).collect::<String>();
    if name.is_empty() { return Err("nom requis".into()); }
    let mac = mac.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
    if let Some(m) = &mac { wol::parse_mac(m)?; }
    let power = store::power_valide(power)?;
    let secret = secret.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let mut s = st.lock().unwrap();
    let t = s.tvs.iter_mut().find(|t| t.id == id).ok_or("TV introuvable")?;
    net::oublier(&t.ip); net::oublier(&ip); // Modifier > Enregistrer = nouvelle empreinte de certificat acceptée
    if t.brand != brand { t.token = None; }
    if secret.is_some() { t.token = secret; }
    (t.name, t.brand, t.ip, t.mac, t.power, t.ir_brand, t.bt) = (name, brand, ip, mac, power, ir_brand, bt.unwrap_or(false));
    let v = vue(t);
    s.save()?;
    Ok(v)
}

/// Mode auto : identifie la marque de la TV à cette IP (IP privée obligatoire).
#[tauri::command]
async fn detect_tv(ip: String) -> Result<Option<Value>, String> {
    Ok(detect::probe(valider_ip(&ip)?).await)
}

#[tauri::command]
fn remove_tv(st: St, id: String) -> Result<(), String> {
    let mut s = st.lock().unwrap();
    if let Some(t) = s.tvs.iter().find(|t| t.id == id) { net::oublier(&t.ip); }
    s.tvs.retain(|t| t.id != id);
    s.save()
}

/// Cherche la MAC de la TV (table ARP, sinon API de la TV allumée) et la mémorise dans son profil.
async fn apprendre_mac(st: &St<'_>, id: &str, brand: &str, ip: &str) -> Option<String> {
    let m = match wol::lookup_mac(ip).await { Some(m) => m, None => detect::mac_via_api(brand, ip).await? };
    let mut s = st.lock().unwrap();
    if let Some(t) = s.tvs.iter_mut().find(|t| t.id == id && t.mac.is_none()) { t.mac = Some(m.clone()); let _ = s.save(); }
    Some(m)
}

/// Appelée après l'ajout d'une TV allumée : retient sa MAC pour pouvoir l'allumer depuis la veille.
#[tauri::command]
async fn learn_mac(st: St<'_>, id: String) -> Result<bool, String> {
    let tv = st.lock().unwrap().get(&id)?;
    if wifi_idx(&tv).is_err() || tv.mac.is_some() { return Ok(tv.mac.is_some()); }
    Ok(apprendre_mac(&st, &id, base(&tv.brand), &tv.ip).await.is_some())
}

async fn envoyer(st: &St<'_>, id: &str, key: Option<&str>) -> Result<(), String> {
    let tv = st.lock().unwrap().get(id)?; // verrou relâché avant tout await
    let b = wifi_idx(&tv).map_err(|_| "TV infrarouge ou Bluetooth sans IP : envoi depuis le téléphone uniquement (ajoute l'IP de la TV pour les applis)".to_string())?;
    let code = key.map(|k| keys::code(k, b)).transpose()?;
    let code = code.as_deref();
    let tok = tv.token.as_deref();
    // MAC apprise automatiquement tant que la TV est allumée : permet de la réveiller plus tard sans rien saisir.
    // La MAC ne sert qu'au réveil : on ne la cherche (arp, requête API) que pour Marche/arrêt, jamais sur une touche ordinaire (latence).
    let mac = match (&tv.mac, key == Some("power")) { (Some(m), _) => Some(m.clone()), (None, true) => apprendre_mac(st, id, base(&tv.brand), &tv.ip).await, (None, false) => None };
    // Marche/arrêt avec MAC connue : on réveille d'abord (une TV en veille n'écoute plus le réseau).
    let reveil = key == Some("power") && match &mac { Some(m) => wol::wake(m, &tv.ip).await.is_ok(), None => false };
    let res: Result<Option<String>, String> = match (b, code) {
        (0, c) => samsung::send(&tv.ip, tok, c).await,
        (1, c) => lg::send(&tv.ip, tok, c).await,
        (_, None) => Ok(None),
        (2, Some(c)) => panasonic::send(&tv.ip, c).await.map(|_| None),
        (3, Some(c)) => http::roku(&tv.ip, c).await.map(|_| None),
        (4, Some(c)) => http::philips(&tv.ip, c).await.map(|_| None),
        (6, Some(c)) => extra::vizio(&tv.ip, tok, c).await.map(|_| None),
        (7, Some(c)) => extra::xiaomi(&tv.ip, c).await.map(|_| None),
        (8, Some(c)) => extra::netcast(&tv.ip, tok, c).await.map(|_| None),
        (9, Some(c)) => extra::firetv(&tv.ip, tok, c).await.map(|_| None),
        (10, Some(c)) => androidtv::envoyer(&tv.ip, c).await.map(|_| None),
        (11, c) => legacy::envoyer(&tv.ip, c).await.map(|_| None),
        (12, Some(c)) => boxfr::freebox(&tv.ip, tok, c).await.map(|_| None),
        (13, Some(c)) => boxfr::orange(&tv.ip, c).await.map(|_| None),
        (_, Some(c)) => sony::send(&tv.ip, tok, c).await.map(|_| None),
    };
    let nouveau = match res {
        Ok(n) => n,
        Err(_) if reveil => None, // TV en veille : le paquet de réveil suffit
        Err(e) => return Err(e),
    };
    if let (Some(n), true) = (nouveau.filter(|n| Some(n.as_str()) != tok), b < 2) {
        let mut s = st.lock().unwrap();
        if let Some(t) = s.tvs.iter_mut().find(|t| t.id == id) { t.token = Some(n); }
        s.save()?;
    }
    Ok(())
}

/// Diagnostic d'une TV : joignabilité réseau (ports de la marque), appairage, applis lues. Lecture seule, aucune touche envoyée.
#[tauri::command]
async fn diagnostic(st: St<'_>, id: String) -> Result<Vec<String>, String> {
    let tv = st.lock().unwrap().get(&id)?; // verrou relâché avant tout await
    let mut o = vec![format!("Profil : marque « {} », IP « {} », jeton {}", tv.brand, if tv.ip.is_empty() { "aucune" } else { &tv.ip }, if tv.token.is_some() { "présent" } else { "absent" })];
    if wifi_idx(&tv).is_err() { o.push("Wi-Fi : IMPOSSIBLE, ce profil n'a pas d'adresse IP (Modifier > Adresse IP de la TV).".into()); return Ok(o); }
    let ports: &[u16] = match base(&tv.brand) { "samsung" => &[8001, 8002], "lg" => &[3001, 3000], "roku" => &[8060], "panasonic" => &[55000], "philips" => &[1925], "sony" => &[80], "samsunglegacy" => &[55000], "vizio" => &[7345, 9000], "xiaomi" => &[6095], "lgnetcast" => &[8080], "firetv" => &[8080], "androidtv" => &[6466, 6467], "freebox" => &[80], "orange" => &[8080], _ => &[] };
    let ip: std::net::Ipv4Addr = valider_ip(&tv.ip)?;
    for p in ports {
        let t = std::time::Instant::now();
        let ok = tokio::time::timeout(std::time::Duration::from_millis(2500), tokio::net::TcpStream::connect((ip, *p))).await.is_ok_and(|r| r.is_ok());
        o.push(format!("Port {p} : {} ({} ms)", if ok { "joignable" } else { "INJOIGNABLE (TV éteinte/en veille, mauvaise IP, autre Wi-Fi, ou autorisation « réseau local / appareils à proximité » refusée à l'appli)" }, t.elapsed().as_millis()));
    }
    if base(&tv.brand) == "samsung" {
        let apps = samsung::apps_rest(&tv.ip).await;
        o.push(if apps.is_empty() { "Applis (API REST Samsung) : aucune lue (TV injoignable ou API fermée)".into() } else { format!("Applis lues sur la TV ({}) : {}", apps.len(), apps.iter().map(|a| a.1.clone()).collect::<Vec<_>>().join(", ")) });
    }
    Ok(o)
}

/// Applications installées sur la TV (Samsung, LG, Roku), pour créer des raccourcis sans deviner leur nom.
#[tauri::command]
async fn list_apps(st: St<'_>, id: String) -> Result<Vec<String>, String> {
    let tv = st.lock().unwrap().get(&id)?; // verrou relâché avant tout await
    wifi_idx(&tv).map_err(|_| "profil sans IP : renseigne l'IP de la TV".to_string())?;
    let tok = tv.token.as_deref();
    let mut v = match base(&tv.brand) {
        "samsung" => samsung::apps(&tv.ip, tok).await?,
        "lg" => lg::apps(&tv.ip, tok).await?,
        "roku" => http::roku_apps(&tv.ip).await?,
        _ => return Err("liste d'applis non gérée par cette marque".into()),
    };
    v.sort_by_key(|n| n.to_lowercase()); v.dedup();
    v.truncate(200);
    Ok(v)
}

/// Appairage par code (Vizio, LG Netcast, Fire TV) : 1) affiche le code sur la TV.
#[tauri::command]
async fn code_afficher(brand: String, ip: String) -> Result<(), String> { extra::code_afficher(&brand, &valider_ip(&ip)?.to_string()).await }

/// 2) valide le code saisi : rend le jeton à enregistrer dans le profil (champ « clé »).
#[tauri::command]
async fn code_finir(brand: String, ip: String, pin: String) -> Result<String, String> { extra::code_finir(&brand, &valider_ip(&ip)?.to_string(), pin.trim()).await }

/// Entrées (HDMI...) de la TV LG : [{id, nom}].
#[tauri::command]
async fn list_sources(st: St<'_>, id: String) -> Result<Vec<Value>, String> {
    let tv = st.lock().unwrap().get(&id)?; // verrou relâché avant tout await
    wifi_idx(&tv).map_err(|_| "profil sans IP : renseigne l'IP de la TV".to_string())?;
    if base(&tv.brand) != "lg" { return Err("liste des entrées : LG webOS seulement".into()); }
    Ok(lg::sources(&tv.ip, tv.token.as_deref()).await?.into_iter().map(|(i, n)| json!({"id": i, "nom": n})).collect())
}

/// Saisie de texte dans le champ actif de la TV (clavier du téléphone/PC) : Samsung, LG, Roku.
#[tauri::command]
async fn send_text(st: St<'_>, id: String, text: String) -> Result<(), String> {
    if text.is_empty() || text.chars().count() > 200 || text.chars().any(|c| c.is_control()) { return Err("texte invalide (1 à 200 caractères)".into()); }
    let tv = st.lock().unwrap().get(&id)?; // verrou relâché avant tout await
    let tok = tv.token.as_deref();
    let cle = format!("TEXT:{text}");
    match base(&tv.brand) {
        "samsung" => samsung::send(&tv.ip, tok, Some(&cle)).await.map(|_| ()),
        "lg" => lg::send(&tv.ip, tok, Some(&cle)).await.map(|_| ()),
        "roku" => http::roku_text(&tv.ip, &text).await,
        _ => Err("saisie de texte non gérée par cette marque".into()),
    }
}

#[tauri::command]
async fn send_key(st: St<'_>, id: String, key: String) -> Result<(), String> { envoyer(&st, &id, Some(&key)).await }

#[tauri::command]
async fn pair(st: St<'_>, id: String) -> Result<(), String> { envoyer(&st, &id, None).await }

#[tauri::command]
async fn scan_tvs() -> Result<Vec<Value>, String> {
    // Sondage du sous-réseau (fiable) + SSDP (complément) en parallèle, fusionnés par IP.
    let (sous, upnp) = futures_util::future::join(detect::scan_sous_reseau(), ssdp::scan()).await;
    let mut v = sous.unwrap_or_default();
    for d in upnp.unwrap_or_default() {
        if !v.iter().any(|x| x["ip"] == d["ip"]) { v.push(json!({"ip": d["ip"], "brand": d["brand"], "name": d["brand"]})); }
    }
    if v.is_empty() { detect::ip_locale().await?; } // erreur claire si pas de réseau local
    Ok(v)
}

#[tauri::command]
async fn check_update() -> Result<Option<Value>, String> { update::check().await }

#[tauri::command]
async fn somme_update(sums: String, name: String) -> Result<String, String> { update::somme_signee(&sums, &name).await }

#[tauri::command]
async fn install_update(app: AppHandle, url: String, name: String, sums: String) -> Result<(), String> {
    update::install(&url, &name, &sums).await?;
    app.exit(0); // l'installeur silencieux prend le relais
    Ok(())
}

/// Ouvre la page de la release dans le navigateur (macOS, deb, rpm : pas d'installation automatique).
#[tauri::command]
fn open_release(url: String) -> Result<(), String> {
    if !update::url_sure(&url) { return Err("adresse non autorisée".into()); }
    #[cfg(windows)]
    let r = std::process::Command::new("explorer.exe").arg(&url).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(&url).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(&url).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
            update::nettoyer();
            net::init(dir.clone());
            androidtv::init(dir.clone());
            app.manage(Mutex::new(Store::load(dir)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![list_tvs, add_tv, update_tv, detect_tv, remove_tv, send_key, send_text, diagnostic, code_afficher, code_finir, list_apps, list_sources, learn_mac, pair, scan_tvs, check_update, install_update, somme_update, open_release])
        .run(tauri::generate_context!())
        .expect("erreur au lancement de ForgeRemote");
}
