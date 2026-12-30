pub fn pcm(looping: bool) -> Vec<u8> {
    let mut wav = b"RIFF....WAVEfmt ".to_vec();
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]);
    wav.extend(8000u32.to_le_bytes());
    wav.extend(16000u32.to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    if looping {
        wav.extend(b"smpl");
        wav.extend(60u32.to_le_bytes());
        let mut words = [0u32; 15];
        words[7] = 1;
        words[11] = 20;
        words[12] = 120;
        wav.extend(words.into_iter().flat_map(u32::to_le_bytes));
    }
    wav.extend(b"data");
    wav.extend(16000u32.to_le_bytes());
    wav.extend([0; 16000]);
    let size = wav.len() as u32 - 8;
    wav[4..8].copy_from_slice(&size.to_le_bytes());
    wav
}
