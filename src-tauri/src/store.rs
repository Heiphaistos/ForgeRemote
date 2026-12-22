//! Liste blanche des TV : seules celles ajoutées ici sont jamais contactées.
use serde::{Deserialize, Serialize};
use std::{net::{IpAddr, Ipv4Addr}, path::PathBuf};

#[derive(Serialize, Deserialize, Clone)]
pub struct Tv {
    pub id: String,
    pub name: String,
    pub brand: String, // samsung | lg | panasonic
    pub ip: String,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub mac: Option<String>,
    /// Marche/arrêt d'un profil Wi-Fi : "auto" (infrarouge si le téléphone en a un), "wifi" ou "ir".
    #[serde(default = "power_auto")]
    pub power: String,
    /// Mode infrarouge ajouté à un profil Wi-Fi (« ir_samsung ») : le profil combine plusieurs modes.
    #[serde(default)]
    pub ir_brand: Option<String>,
    /// Bluetooth ajouté au profil (l'appareil est mémorisé côté interface).
    #[serde(default)]
    pub bt: bool,
}

fn power_auto() -> String { "auto".into() }

pub fn power_valide(p: Option<String>) -> Result<String, String> {
    match p.as_deref() { None | Some("") | Some("auto") => Ok("auto".into()), Some("wifi") => Ok("wifi".into()), Some("ir") => Ok("ir".into()), _ => Err("mode marche/arrêt inconnu".into()) }
}

pub struct Store { path: PathBuf, pub tvs: Vec<Tv>, illisible: bool }

/// IP privée uniquement : empêche d'envoyer quoi que ce soit hors du réseau local.
pub fn valider_ip(s: &str) -> Result<Ipv4Addr, String> {
    match s.trim().parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) if a.is_private() || a.is_loopback() => Ok(a),
        _ => Err("IP invalide : adresse du réseau local attendue (ex. 192.168.1.20)".into()),
    }
}

impl Store {
    pub fn load(dir: PathBuf) -> Self {
        let path = dir.join("tvs.json");
        // Indéchiffrable OU JSON abîmé : copie gardée (coffre::garder_copie), puis liste vide utilisable (on peut
        // réappairer). Écriture refusée seulement si la copie n'a pas pu être faite.
        let (tvs, illisible) = match crate::coffre::lire(&path) {
            Ok(None) => (Vec::new(), false),
            Ok(Some(t)) => match serde_json::from_slice(&t) {
                Ok(v) => (v, false),
                Err(_) => (Vec::new(), crate::coffre::garder_copie(&path).is_err()),
            },
            Err(_) => (Vec::new(), crate::coffre::garder_copie(&path).is_err()), // copie déjà faite par lire() : simple vérification
        };
        Store { path, tvs, illisible }
    }
    pub fn save(&self) -> Result<(), String> {
        // Liste chargée vide faute de pouvoir déchiffrer : ne pas écraser les appairages existants.
        if self.illisible { return Err("liste des TV illisible sur ce compte Windows : rien n'est enregistré tant qu'une copie de l'ancien fichier n'a pas pu être faite".into()); }
        if let Some(d) = self.path.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        let tmp = self.path.with_extension("tmp"); // écriture atomique
        let json = serde_json::to_vec_pretty(&self.tvs).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, crate::coffre::proteger(&json)?).map_err(|e| e.to_string())?; // jetons des TV chiffrés au repos
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }
    pub fn get(&self, id: &str) -> Result<Tv, String> {
        self.tvs.iter().find(|t| t.id == id).cloned().ok_or_else(|| "TV non autorisée".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::valider_ip;
    #[test]
    fn ip_privee_seulement() {
        assert!(valider_ip("192.168.1.20").is_ok());
        assert!(valider_ip("10.0.0.5").is_ok());
        assert!(valider_ip("8.8.8.8").is_err());
        assert!(valider_ip("169.254.169.254").is_err());
        assert!(valider_ip("evil.com").is_err());
    }
}
