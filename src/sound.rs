//! 提示音：真实颤音琴录音混成的两段，来源和混法见 `dev/chime.py`。完成是上行的滚奏，等待处理是下行的「叮咚」。
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Chime { Done, Ask }

impl Chime {
    fn wav(self) -> &'static [u8] {
        match self {
            Chime::Done => include_bytes!("../sounds/done.wav"),
            Chime::Ask => include_bytes!("../sounds/ask.wav"),
        }
    }
}

/// 立刻返回，声音在后台放。没有声卡就什么也不发生。
pub fn play(chime: Chime) -> bool {
    // 异步播放时系统直接读这块内容，编进程序里的一直都在
    unsafe { PlaySoundW(chime.wav().as_ptr().cast(), std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 文件完整、没有爆音，开头结尾接近零，不会「啪」一声
    #[test]
    fn wavs_are_whole_and_clean() {
        for c in [Chime::Done, Chime::Ask] {
            let b = c.wav();
            assert_eq!((&b[..4], &b[8..16], &b[36..40]), (&b"RIFF"[..], &b"WAVEfmt "[..], &b"data"[..]));
            assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize, b.len() - 8);
            assert_eq!(u32::from_le_bytes(b[40..44].try_into().unwrap()) as usize, b.len() - 44);
            let s: Vec<i32> = b[44..].chunks(2).map(|x| i16::from_le_bytes([x[0], x[1]]) as i32).collect();
            let top = s.iter().map(|x| x.abs()).max().unwrap();
            assert!((10_000..30_000).contains(&top), "{top}");
            assert!(s[..2].iter().chain(&s[s.len() - 2..]).all(|x| x.abs() < 100));
        }
    }
}
