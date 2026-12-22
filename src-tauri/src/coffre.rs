//! Chiffrement au repos des secrets locaux (clé RSA du client Android TV, jetons des TV).
//! Windows : DPAPI (lié à la session de l'utilisateur). Autres plateformes : stockage privé de l'appli, inchangé.
//! Un ancien fichier en clair (sans en-tête) est encore lu ; il est rechiffré à la prochaine écriture.

const ENTETE: &[u8] = b"FRDP1\0";

pub fn proteger(clair: &[u8]) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    { let mut v = ENTETE.to_vec(); v.extend(dpapi::chiffrer(clair)?); Ok(v) }
    #[cfg(not(windows))]
    { Ok(clair.to_vec()) }
}

pub fn ouvrir(donnees: Vec<u8>) -> Result<Vec<u8>, String> {
    match donnees.strip_prefix(ENTETE) {
        #[cfg(windows)]
        Some(c) => dpapi::dechiffrer(c),
        #[cfg(not(windows))]
        Some(_) => Err("secret chiffré sur une autre plateforme".into()),
        None => Ok(donnees),
    }
}

/// Lit un secret : `None` si le fichier n'existe pas. Un ancien fichier en clair est rechiffré sur place.
/// Indéchiffrable (autre compte Windows, autre PC) : copie gardée (`garder_copie`) et erreur, pour que
/// l'appelant ne réécrive jamais par-dessus (clé RSA régénérée, liste de TV vidée = appairages perdus).
pub fn lire(p: &std::path::Path) -> Result<Option<Vec<u8>>, String> {
    let b = match std::fs::read(p) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let en_clair = !b.starts_with(ENTETE);
    match ouvrir(b) {
        Ok(c) => {
            if en_clair {
                if let Ok(chiffre) = proteger(&c) { let _ = std::fs::write(p, chiffre); }
            }
            Ok(Some(c))
        }
        Err(e) => {
            let bak = garder_copie(p)?;
            Err(format!("{} illisible sur ce compte ({e}) : copie gardée dans {}", p.display(), bak.display()))
        }
    }
}

/// Copie d'un fichier qu'on va remplacer faute de pouvoir le lire, nommée d'après son contenu : chaque version
/// différente est gardée, la même n'est copiée qu'une fois. Erreur si la copie échoue (l'appelant n'écrit alors rien).
pub fn garder_copie(p: &std::path::Path) -> Result<std::path::PathBuf, String> {
    use sha2::Digest;
    let b = std::fs::read(p).map_err(|e| e.to_string())?;
    let h = sha2::Sha256::digest(&b);
    let nom: String = h[..12].iter().map(|x| format!("{x:02x}")).collect();
    let bak = p.with_extension(format!("illisible-{nom}.bak"));
    // Copie déjà là ET identique : rien à faire. Sinon (absente, ou tronquée par un arrêt brutal) : écrite à côté
    // puis renommée, pour qu'une copie partielle ne passe jamais pour bonne.
    if std::fs::read(&bak).ok().as_deref() != Some(&b[..]) {
        let tmp = bak.with_extension("tmp");
        std::fs::write(&tmp, &b).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &bak).map_err(|e| e.to_string())?;
    }
    Ok(bak)
}

#[cfg(windows)]
mod dpapi {
    use std::ffi::c_void;
    #[repr(C)]
    struct Blob { len: u32, data: *mut u8 }
    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(i: *const Blob, d: *const u16, e: *const Blob, r: *mut c_void, p: *mut c_void, f: u32, o: *mut Blob) -> i32;
        fn CryptUnprotectData(i: *const Blob, d: *mut *mut u16, e: *const Blob, r: *mut c_void, p: *mut c_void, f: u32, o: *mut Blob) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" { fn LocalFree(p: *mut c_void) -> *mut c_void; }
    const UI_INTERDITE: u32 = 1;

    fn appel(entree: &[u8], chiffrer: bool) -> Result<Vec<u8>, String> {
        let i = Blob { len: u32::try_from(entree.len()).map_err(|_| "secret trop grand")?, data: entree.as_ptr() as *mut u8 };
        let mut o = Blob { len: 0, data: std::ptr::null_mut() };
        // SAFETY : blobs valides le temps de l'appel ; la sortie allouée par Windows est copiée puis libérée par LocalFree.
        let ok = unsafe {
            if chiffrer { CryptProtectData(&i, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), UI_INTERDITE, &mut o) }
            else { CryptUnprotectData(&i, std::ptr::null_mut(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), UI_INTERDITE, &mut o) }
        };
        if ok == 0 || o.data.is_null() { return Err("DPAPI : échec".into()); }
        let v = unsafe { std::slice::from_raw_parts(o.data, o.len as usize).to_vec() };
        unsafe { LocalFree(o.data as *mut c_void) };
        Ok(v)
    }
    pub fn chiffrer(c: &[u8]) -> Result<Vec<u8>, String> { appel(c, true) }
    pub fn dechiffrer(c: &[u8]) -> Result<Vec<u8>, String> { appel(c, false) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn aller_retour_et_ancien_clair() {
        let c = super::proteger(b"secret").unwrap();
        assert_eq!(super::ouvrir(c).unwrap(), b"secret");
        assert_eq!(super::ouvrir(b"{\"a\":1}".to_vec()).unwrap(), b"{\"a\":1}");
        #[cfg(windows)]
        assert!(!super::proteger(b"secret").unwrap().windows(6).any(|w| w == b"secret"));
    }

    #[test]
    fn lire_rechiffre_le_clair_et_garde_l_illisible() {
        let d = std::env::temp_dir().join(format!("fr-coffre-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (clair, casse) = (d.join("a.json"), d.join("b.json"));
        assert_eq!(super::lire(&d.join("absent")).unwrap(), None);
        std::fs::write(&clair, b"{}").unwrap();
        assert_eq!(super::lire(&clair).unwrap().unwrap(), b"{}");
        #[cfg(windows)]
        {
            assert!(std::fs::read(&clair).unwrap().starts_with(super::ENTETE), "rechiffré sur place");
            let mut b = super::ENTETE.to_vec(); b.extend([1u8; 40]);
            std::fs::write(&casse, &b).unwrap();
            assert!(super::lire(&casse).is_err());
            assert!(super::lire(&casse).is_err());
            let copies: Vec<_> = std::fs::read_dir(&d).unwrap().flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("b.illisible-")).collect();
            assert_eq!(copies.len(), 1, "même contenu illisible : une seule copie");
            assert_eq!(std::fs::read(copies[0].path()).unwrap(), b);
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
