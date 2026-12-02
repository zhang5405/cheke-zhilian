//! API key 的保管：用 Windows 的 DPAPI 加密之后再放进库。
//!
//! 规划 4.2 节要求 key 不能明文落盘。库本身已经是加密的，这里再加一层：
//! DPAPI 的密钥归「这台电脑上的这个 Windows 用户」，别人就算拿到了库文件和库的密钥，
//! 换个账号也解不开 key。规划写的是放进「凭据管理器」，这里是同一套机制（DPAPI）的另一种用法，
//! 密文直接存在库里，不用再去动系统的凭据库。

/// 加密时掺进去的一段固定内容。别的程序即使也在这个账号下跑，没带这段内容一样解不开。
const ENTROPY: &[u8] = b"cheke-zhilian/model-api-key/v1";
/// 永远不弹出 Windows 的确认对话框
const UI_FORBIDDEN: u32 = 0x1;

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;

    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            data_in: *const Blob,
            description: *const u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            data_in: *const Blob,
            description: *mut *const u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut Blob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    fn blob(bytes: &[u8]) -> Blob {
        Blob { len: bytes.len() as u32, data: bytes.as_ptr() as *mut u8 }
    }

    /// 调完 DPAPI 把输出拷成 Vec，并且把 Windows 分配的那块内存还回去
    unsafe fn take(out: Blob) -> Result<Vec<u8>, String> {
        // SAFETY: Windows 保证 out.data 指向 out.len 个有效字节；拷完马上还回去，之后不再碰它
        unsafe {
            if out.data.is_null() {
                return Err("Windows 没有返回内容".into());
            }
            let bytes = std::slice::from_raw_parts(out.data, out.len as usize).to_vec();
            LocalFree(out.data as *mut c_void);
            Ok(bytes)
        }
    }

    fn os_error(what: &str) -> String {
        format!("{what}（Windows 错误 {}）", std::io::Error::last_os_error())
    }

    pub fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        unsafe {
            let input = blob(plain);
            let entropy = blob(super::ENTROPY);
            let mut out = Blob { len: 0, data: std::ptr::null_mut() };
            // SAFETY: 入参都指向还活着的内存，出参由 Windows 分配、马上在 take 里释放
            if CryptProtectData(
                &input,
                std::ptr::null(),
                &entropy,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                super::UI_FORBIDDEN,
                &mut out,
            ) == 0
            {
                return Err(os_error("加密 API key 失败"));
            }
            take(out)
        }
    }

    pub fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
        unsafe {
            let input = blob(cipher);
            let entropy = blob(super::ENTROPY);
            let mut out = Blob { len: 0, data: std::ptr::null_mut() };
            if CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                &entropy,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                super::UI_FORBIDDEN,
                &mut out,
            ) == 0
            {
                return Err(os_error("解不开 API key"));
            }
            take(out)
        }
    }
}

/// 加密。换了个 Windows 账号是解不开的，所以这里失败要原样告诉用户。
#[cfg(windows)]
pub fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    imp::protect(plain)
}

/// 解密。
#[cfg(windows)]
pub fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
    imp::unprotect(cipher)
}

#[cfg(not(windows))]
pub fn protect(_plain: &[u8]) -> Result<Vec<u8>, String> {
    Err("这个程序只在 Windows 上保管 API key".into())
}

#[cfg(not(windows))]
pub fn unprotect(_cipher: &[u8]) -> Result<Vec<u8>, String> {
    Err("这个程序只在 Windows 上保管 API key".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_survives_the_round_trip() {
        let key = b"0123456789abcdef.ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let cipher = protect(key).expect("这台电脑上应该能加密");
        assert_ne!(&cipher[..], &key[..], "密文不该等于明文");
        assert!(!cipher.windows(16).any(|w| w == &key[..16]), "密文里不该出现明文");
        assert_eq!(unprotect(&cipher).unwrap(), key);
    }

    #[test]
    fn two_calls_give_different_ciphers_and_tampering_is_detected() {
        let cipher1 = protect(b"same-key").unwrap();
        let cipher2 = protect(b"same-key").unwrap();
        assert_ne!(cipher1, cipher2, "DPAPI 每次加密都会掺随机内容");
        let mut broken = cipher1.clone();
        let mid = broken.len() / 2;
        broken[mid] ^= 0xff;
        assert!(unprotect(&broken).is_err(), "密文被改过就该解不开");
    }
}
