use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::os::unix::io::FromRawFd;

fn codec_name(
    hdaudio_fd: i32,
    card_num: &[u8],
    address: &[u8],
    card_fd: i32,
    codec_entry: &[u8],
) -> Option<String> {
    // sysfs: /sys/bus/hdaudio/devices/hdaudioC<card>D<address>/{vendor,chip}_name
    let mut dev = [0u8; 64];
    let dev_len = 9 + card_num.len() + address.len();
    if dev_len < dev.len() && hdaudio_fd >= 0 {
        dev[..7].copy_from_slice(b"hdaudio");
        dev[7] = b'C';
        dev[8..8 + card_num.len()].copy_from_slice(card_num);
        dev[8 + card_num.len()] = b'D';
        dev[9 + card_num.len()..9 + card_num.len() + address.len()].copy_from_slice(address);
        let dev_name = &dev[..9 + card_num.len() + address.len()];
        let mut line = [0u8; 128];
        let vendor = crate::utils::read_line_at(hdaudio_fd, dev_name, b"/vendor_name", &mut line)
            .map(|n| String::from_utf8_lossy(&line[..n]).into_owned());
        let chip = crate::utils::read_line_at(hdaudio_fd, dev_name, b"/chip_name", &mut line)
            .map(|n| String::from_utf8_lossy(&line[..n]).into_owned());
        if let (Some(vendor), Some(chip)) = (vendor, chip)
            && !vendor.is_empty()
            && !chip.is_empty()
        {
            return Some(format!("{vendor} {chip}"));
        }
    }
    // The proc diagnostic dump can wake the codec. Only read it if the
    // corresponding device does not expose both names through sysfs.
    let mut buf = [0u8; 4096];
    {
        let n = crate::utils::read_file_at(card_fd, codec_entry, b"", &mut buf)?;
        for raw_line in buf[..n].split(|&b| b == b'\n') {
            if let Some(value) = raw_line.strip_prefix(b"Codec:") {
                return Some(String::from_utf8_lossy(value).trim().to_owned());
            }
        }
        if n < buf.len() {
            return None;
        }
        // Dump longer than the stack buffer without a Codec line yet:
        // fall through to the streaming heap reader below.
    }
    let fd = {
        let mut path = [0u8; 256];
        if codec_entry.len() >= path.len() {
            return None;
        }
        path[..codec_entry.len()].copy_from_slice(codec_entry);
        let fd = unsafe {
            libc::openat(
                card_fd,
                path.as_ptr() as *const libc::c_char,
                libc::O_RDONLY | libc::O_CLOEXEC,
            )
        };
        if fd >= 0 { Some(fd) } else { None }
    }?;
    let mut reader = BufReader::with_capacity(512, unsafe { std::fs::File::from_raw_fd(fd) });
    let mut line = String::new();
    while reader.read_line(&mut line).ok()? != 0 {
        if let Some(value) = line.strip_prefix("Codec:") {
            return Some(value.trim().to_owned());
        }
        line.clear();
    }
    None
}

fn number_after<'a>(name: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    let number = name.strip_prefix(prefix)?;
    (!number.is_empty() && number.iter().all(|b| b.is_ascii_digit())).then_some(number)
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut codecs = Vec::new();
    let mut first_card: Option<String> = None;
    let hdaudio_fd = crate::utils::open_dir_bytes(b"/sys/bus/hdaudio/devices").unwrap_or(-1);

    // Nested scans: /proc/asound/card<N>/codec#<addr>, all relative.
    let opened = crate::utils::scan_dir(c"/proc/asound", |card_name, asound_fd| {
        let Some(card_num) = number_after(card_name, b"card") else {
            return;
        };
        let card_num = card_num.to_vec();
        crate::utils::scan_dir_at(asound_fd, card_name, |codec_entry, card_fd| {
            let Some(address) = number_after(codec_entry, b"codec#") else {
                return;
            };
            if let Some(cn) = codec_name(hdaudio_fd, &card_num, address, card_fd, codec_entry) {
                if first_card.is_none() {
                    first_card = Some(format!("card{}", String::from_utf8_lossy(&card_num)));
                }
                if !codecs.contains(&cn) {
                    codecs.push(cn);
                }
            }
        });
    });
    if hdaudio_fd >= 0 {
        unsafe { libc::close(hdaudio_fd) };
    }
    if !opened || codecs.is_empty() {
        return None;
    }
    let display = codecs.join(", ");
    let mut vars = HashMap::with_capacity(3);
    vars.insert("c".into(), display.clone());
    vars.insert("codec".into(), display.clone());
    if let Some(card) = first_card {
        vars.insert("card".into(), card);
    }
    Some((display, vars))
}
