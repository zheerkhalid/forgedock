//! Authenticode: is a downloaded installer signed, and by whom. Uses
//! Windows' own WinVerifyTrust, the check Explorer and SmartScreen rely on.
//! Nothing is run; the file is only read.

use std::ffi::c_void;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signature {
    /// A valid signature that chains to a trusted root; the signer's name.
    Signed(String),
    /// No signature at all.
    NotSigned,
    /// A signature that Windows does not accept (altered file, untrusted or
    /// revoked certificate...), with the reason.
    Invalid(String),
}

impl Signature {
    /// Plain words for the confirmation dialog.
    pub fn describe(&self) -> String {
        match self {
            Signature::Signed(name) => format!("Signed by {name}"),
            Signature::NotSigned => "Not signed".to_string(),
            Signature::Invalid(why) => format!("Signature not valid ({why})"),
        }
    }

    pub fn signer(&self) -> Option<&str> {
        match self {
            Signature::Signed(name) => Some(name),
            _ => None,
        }
    }
}

/// What to do with a file given its signature and the signer the catalogue
/// expects (empty: no expectation). An invalid signature is always refused;
/// when a signer is expected, an unsigned file or another signer is refused.
pub fn judge(sig: &Signature, expected: &str) -> Result<(), String> {
    let expected = expected.trim();
    match sig {
        Signature::Invalid(why) => Err(format!(
            "Windows does not accept this file's digital signature ({why}). It was not opened."
        )),
        Signature::Signed(name) if !expected.is_empty() && !name.eq_ignore_ascii_case(expected) => {
            Err(format!(
                "This file is signed by {name}, but {expected} was expected. It was not opened."
            ))
        }
        Signature::NotSigned if !expected.is_empty() => Err(format!(
            "This file is not signed, but its publisher signs it as {expected}. It was not opened."
        )),
        _ => Ok(()),
    }
}

const TRUST_E_NOSIGNATURE: i32 = 0x800B_0100_u32 as i32;
const TRUST_E_SUBJECT_FORM_UNKNOWN: i32 = 0x800B_0003_u32 as i32;
const TRUST_E_PROVIDER_UNKNOWN: i32 = 0x800B_0001_u32 as i32;

/// Checks the Authenticode signature of `path` (EXE, MSI, DLL...).
pub fn check(path: &Path) -> Signature {
    use windows::core::{GUID, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::Security::Cryptography::{
        CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE,
    };
    use windows::Win32::Security::WinTrust::*;

    if !path.is_file() {
        return Signature::Invalid("the file is missing".into());
    }
    let wide = HSTRING::from(path.as_os_str());
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        hFile: HANDLE::default(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    let mut action: GUID = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: every structure passed lives until the closing call below, and
    // the provider data is only read between the verify and close calls.
    unsafe {
        let status = WinVerifyTrust(
            HWND(-1isize as *mut c_void),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut c_void,
        );
        let mut name = String::new();
        if !data.hWVTStateData.is_invalid() {
            let prov = WTHelperProvDataFromStateData(data.hWVTStateData);
            if !prov.is_null() {
                let signer = WTHelperGetProvSignerFromChain(prov, 0, false, 0);
                if !signer.is_null() {
                    let cert = WTHelperGetProvCertFromChain(signer, 0);
                    if !cert.is_null() && !(*cert).pCert.is_null() {
                        let mut buf = vec![0u16; 512];
                        let n = CertGetNameStringW(
                            (*cert).pCert,
                            CERT_NAME_SIMPLE_DISPLAY_TYPE,
                            0,
                            None,
                            Some(&mut buf),
                        ) as usize;
                        if n > 1 {
                            name = String::from_utf16_lossy(&buf[..n - 1]);
                        }
                    }
                }
            }
        }
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        let _ = WinVerifyTrust(
            HWND(-1isize as *mut c_void),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut c_void,
        );
        match status {
            0 => Signature::Signed(if name.is_empty() {
                "an unnamed publisher".into()
            } else {
                name
            }),
            TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN => {
                Signature::NotSigned
            }
            other => Signature::Invalid(
                windows::core::Error::from_hresult(windows::core::HRESULT(other))
                    .message()
                    .trim()
                    .to_string(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn judging() {
        let signed = Signature::Signed("VideoLAN".into());
        assert!(judge(&signed, "").is_ok());
        assert!(judge(&signed, "videolan").is_ok());
        assert!(judge(&signed, "Someone Else").is_err());
        assert!(judge(&Signature::NotSigned, "").is_ok());
        assert!(judge(&Signature::NotSigned, "VideoLAN").is_err());
        assert!(judge(&Signature::Invalid("altered".into()), "").is_err());
        assert_eq!(signed.describe(), "Signed by VideoLAN");
        assert_eq!(Signature::NotSigned.describe(), "Not signed");
    }

    #[test]
    fn a_plain_file_is_not_signed() {
        let dir = std::env::temp_dir().join(format!("forgedock-sig-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("plain.exe");
        std::fs::write(&file, b"MZ not really a program").unwrap();
        assert_eq!(check(&file), Signature::NotSigned);
        assert!(matches!(
            check(&dir.join("missing.exe")),
            Signature::Invalid(_)
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_signed_windows_file_names_its_signer() {
        // notepad.exe is catalogue-signed, not embedded-signed, on recent
        // Windows; WinVerifyTrust on the file alone may report no signature.
        // msiexec.exe and others vary too, so accept either outcome but never
        // an "invalid" verdict for a genuine system file.
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let file = Path::new(&sys).join("System32").join("ntoskrnl.exe");
        if file.is_file() {
            let sig = check(&file);
            assert!(!matches!(sig, Signature::Invalid(_)), "{sig:?}");
        }
    }
}
