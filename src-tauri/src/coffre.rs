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
}
