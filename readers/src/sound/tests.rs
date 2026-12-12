//! The sound module's tests. The real samples are the first bytes of
//! small files ffmpeg wrote, kept deflated as hex; what the whole files
//! say was checked against ffprobe. The rest are headers built here.

use super::*;
use std::io::Read;

/// A sample's bytes: hex, inflated.
fn sample(hex: &[&str]) -> Vec<u8> {
    let hex = hex.concat();
    let packed: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(&packed[..]).read_to_end(&mut out).unwrap();
    out
}

/// The format `bytes` named `name` is detected as, and what its header
/// says: `picture size; codecs; milliseconds; title`.
fn facts(name: &str, bytes: &[u8]) -> (String, String) {
    let id = crate::detect::detect_name(bytes, name).format.id;
    let f = crate::scratch::file(name, bytes);
    let info = crate::probe::probe(&f, id).unwrap();
    let size = if info.width > 0 { format!("{} × {}", info.width, info.height) } else { String::new() };
    let ms = if info.ms > 0 { info.ms.to_string() } else { String::new() };
    let title = info.tags.iter().find(|t| t.0 == "title").map_or(String::new(), |t| t.1.clone());
    (id.to_string(), [size, info.codec(), ms, title].join("; ").trim_end_matches([';', ' ']).to_string())
}

const A_AC3: &[&str] = &[
    "78da0180007fff0b77593454402f842be1877b875dfbe7d5df3e7ef9f3e7cfa1577cf8cbfbe90300ff5e9f64e1efe46b",
    "140c91853faf8fb7313fc3cf7d6a3d9146e71bc7b0beb00ef508f45f2984a8b1f86169865881fabb90090989e0ea8a6b",
    "938687b98a43f76e46240ed43194f433ab3b45d652a137da2dd2210ee0f814e4783348f4bc6af54df14414",
];
const A_EAC3: &[&str] = &[
    "78da0180007fff0b7701a07287c0002107a470c3bdc3aefdf3eaef9f3f7cf9f3e7d0abbe7c0c03fd7a7d9387bf91ac50",
    "324614febe3edcc4ff03cf7d6a3d9146e71bc4ec2beb003bcd08bd1732984a958fc30b4c4caf40eb572c80484c4f072a",
    "28d7537f436e61483f6b6f18903b50c653d0ceaced17594a826eda16e887a1ce0f814e4783348f693e3df5",
];
const A_DTS: &[&str] = &[
    "78daabffd7c0f8c7c6fec3d6078c160cccefeb1fb0dd9693ff54ffa781818189010a54358e0914cf7a66da1b2db265c9",
    "3109278116458e542c620e50f55a478aae567ded9eb2da6fa5564be6c5652e73b952bc84d47c7a8d58dcd0e500f48531",
    "16",
];
const A_THD: &[&str] = &[
    "78da5b60f5ffc68fa2fc5d0c010b18b7073100414fbd80080314986828687e7cc5c0c02800e4bc58eb002499ee352931",
    "6cd97d2085814392f9db024557ad8838be9adbd31eda5c52907865c5c8c0c01c53e1bd794e8b86f98403f35c18d84c12",
    "4ef2dc38fbdaeeccfdb7dfef1be747179c79c0cbc090c035d1a14190bd1a00644b2cd7",
];
const A_MLP: &[&str] = &[
    "78da6b30fe7fe34751fe6efe7e0686ed410e0c0c0cbdb304587d1819181a1a18e499372a287d7cc500012fd682a4d516",
    "b43e56b813c22827f8a454f2f0fe95f7da6eb930d754844ac6ef98ad5fd15031df87e1a200834069f577ed6991ff7fa7",
    "7a79cd10d17fc0cbc090c035d1a1437ffa9c899ee1d9efabeb96a67edf3aed9c3c0078fc3151",
];
const A_WV: &[&str] = &[
    "78da0180007fff7776706bae4e000010040000885801000000000044ac00000518bc047aeb59b5020157560301797e04",
    "0200f86af70503fa063f0657078a3e2700ffffbec0ddffbf5fd8ff7fcc054a431d14d5d0a942443c02032bbc45b8a91b",
    "5b62f079e832d56a2278a92d61c2d8fd00463a9488920133c2b7ab1c82d63219228faf2f20d168c4e130ca",
];
const A_TTA: &[&str] = &[
    "78da0180007fff5454413101000100100044ac000088580100467b496b1a3b00003e36000092152f1200f0bf01cad086",
    "36f4a10f5528420b0aa0bef3b23b6eb6cf169bababa1527a689e6b767d1a5426498b090a4400c1224791285bcc81094e",
    "8049e6996b340965945352496595555241c58c18305bac445952f0e70e1c3461b03c41f263d34235de2dc1",
];
const A_AU: &[&str] = &[
    "78dad32bce4b616060506060da2800a4991918d6b80069460638606460fccff497f907cb3bd6076c67d83770f4722671",
    "e972bde35ec2e3c7f386b786f73f5f29df6d7e63fe6afe2dfc77f9bff1ffe7ffc1ff907f177f33bf0ddf33be263e3ede",
    "5e9ebf3c89dc3bb859b85c38ab3896b39f627bc6fa87959b4594590a009abb2208",
];
const A_CAF: &[&str] = &[
    "78da4b4e4c4b6360646048492d4e6680000587a71d0d20464e41722e9062826246281648ce48cc83aae56148018b8141",
    "665e5a3e94a90ed25392599293ca109c985b00a452f392f353528b187c12cbd2cc0cf40ccdf40c0d0c185200fa2b162b",
];
const A_RM: &[&str] = &[
    "78dad30bf27563606010628001b68020ff00206d04c42c2d0e60cc2000e430e603891c0606f62770b50c8c790c4c0ccc",
    "cefe7e21408e34487770626e414e2a03b3634a224881af4b4010902a01ab66e67500638871a60863d82f088464a42a84",
    "65a6a4e62b049714a526e68a948138fa15ba0579ba407e0e980b54aa04c2619e2efe416186060c0e0c060c9260232024",
    "8700c2ced9204b1818cb19c0988105c45d8864e713b09d8ea52999703b13411c849d602e50a9a75e51e25f900140da84",
    "71aba901d8304ba0d74126b28a3a3070fd69006346880d6b5c18409e6464f1cc2b316049c94b2d815aeae218e2c8c0b0",
    "c015ccc9011100bdaa4149",
];
const A_MXF: &[&str] = &[
    "78daed58cb8fdb64109ff95ece6313bc8f2c9b9e562aa854486db0aba55212a587888db4542c70e550241e421404483c",
    "6e64e905244e883f800b27c48d13882b881b127f0167fe05a4323376ecb1b355bdbb70a970b471fcf37cf3fc7de3f186",
    "fed3378c47eca141340eee017c0e0816c0c0a947f821ffb10b0f3a02e97498ebc43643a40fe21c373db464ea0e967274",
    "1dec6a9d95eb4f51aee9b6a1ab1849c13dc063f8fff8578fa0ebef113e8b62425fa3bfad49272f001d0361c3d8ac4a12",
    "198c892d30f6aa48e85926d2886324ac9080e802afb21a3154db713b473c1a63c5564721b1c8742b08793459ad327e3f",
    "42a6c80435c2ab2646239611ab11f670e234e259c66b24629950899d7c9c445aa6c3322d8d04d233441d296b1e9a0a42",
    "515cd132bc08662bcd0ead6307618eaa16b1205efb83e4cfdc553ca462cc4db1ca5a4e06cc2b990f247358f190e35a14",
    "0866498545a1993d62e4a8ccf3c8794134372c4b2daa55a6384cb1ca45a2188c5a4504a45571c59f40dd630b2b9a49cf",
    "a696e192c2a6ceaa65b20eaaabc8c74121e3b80b0542561e22231cc66cb5ca89f52ec0685577cf9a596654d48285388a",
    "915188ec9491d35130966c1432591090f40a7fc865d69c94fea06782436234c2c692dd953fbcaac58857322888d308b3",
    "37091ae1969c441a61f6266d8d6c30d2d24897918e467a8c7435d267e471eda158ef973228294be232767e4818482e55",
    "10aa6a32cc91b620b43392ed42662fcb73b2a310616652722cdb4c906ca93c6360645078e8719b6552b5ca5bce46aa33",
    "2fdc485b4a067913a6ba5ea2398d943fb273535d0bcb2ea6ba5e9685d2a0adb3ade9cabaa32d298aa6b6f099104ee2b4",
    "d49c6d1d9846a50c66ab50e9115bd3d2167dd8c359d157692f0741565cf5b277281db35e89f0a040882f34072126cc82",
    "ea5ad21366ad4286371823459f67848dcd3a0a915db084923fa49a68b7b415848496ae8290a265a820b40d965105a128",
    "96ad0a42db60da5659cd32df518804b63e86c06f8fd6f3ff657efef3711d4e7e9c7420fefebbf913d79fbcfdeb57f7a1",
    "9b3df8a1b55a31f6d4c7ed380266138e03ecf199e73bb56a43246d05eb09d62ee6c0623e1c77e0e67967c471b7f4ac1a",
    "cb084e7ea9c5225e4dda6b184e10faf01c7dde81f7e0757893c7061a705f806378065e857db80d1fc22774e7031e1fa0",
    "0313886548a2d10176e00046708d240fe47b441f1a05e0123c4f6b3f823768fd537017de827745cb551e2fb40f577f26",
    "2fcc2494914c226da31ad71ebc520b4b123b4432924dedfa9eec4c75cdf771684e2d5abc6eec004ebeac59c36c1e81fd",
    "d0c9a7317a0e6cff7df38b97be7effc6b77486ec074d28654073a77edbb2dc4a6fbbe6295f63edda54bd1bc371cd3951",
    "b2c08c9b0b27671a56c4f890b123c5e445959f613dfcc7d60c8810b58582c4f48893ce664ac509b589d3f2ebd60decc0",
    "51cd806b6260806514349a1b180e2c2034c90ee6d931e7c80e36c90ed69c370db363d70d6cc2dd9a01dbc4c096cacee6",
    "c3898a9b26cb4893f4993c7df61ce9334dd267ead199e6e9334dd2f75003e74c9fad1a7f164ebea95997ded3a073e039",
    "3a87ad5dbbdab53fc4ca9a687d2fcee14ecd61111aa9028f5c91bae209343bbdf1f66bedacbf4eefd319662fd0be6c13",
    "86d90bb42fdba47dd9ffb07d39ddbe06340a9e213bae4976dc05da976bb2ffdc59dbd7c346b87cffd5d2f722ffbbec72",
    "cdbe907214b20c3e80d8c5e895589633bf27a2dfdc4a7c7eedf2eb4c0fbd49e6e7767ebf95dfefe478373ba759e55a69",
    "de6ed3567ea6dadf4f23de416946f9381553f0579a99f833d9a07c273d995078a331784d74f72506615d52e6d5d21ba3",
    "e1022cf99eeddd5a46b49f964cb2a5e3af406a36962d56d684755e77fd5d7ad73a03eb7c13d6f90b747ddf8475feac5d",
    "ff7cac3be4b7a3b74f611de6acb319eb7e5ad658570cf8530388535b0a4df3378d69568278daa1aa9929930d3fae99bf",
    "0c8b9a6d9969af3478e6cc7233b3500e03b5b7be3f1ec1fffffe03575a1177",
];
const A_VOC: &[&str] = &[
    "78da732e4a4d2cc92c4b5508cbcf4c4e5570cbcc49959262106194176464626178c9d0d0d8d8d4dcd2dad6ded1d9d5d5",
    "ddd3d3dbdbd7d78f007d7d7dbd3d3ddddd5d9d1ded6dadad2dcd4d8d0df575b535d5559515e565a5a525c5c545458585",
    "05085058585854545c52525a565e515159050038c2382e",
];
const A_W64: &[&str] = &[
    "78da2bca4c4bd39b785e70e9358ddb2c0719182a3632318040796259eae73597057b2e321cf0efbbdd95965ba280ccd7",
    "60800046207459c3c0d011c1c8c0c420c09092589288a20e6a1e48e97fc6bf4c3f98dfb13c603dc3b681bd9723895397",
    "0b00b5e92b89",
];
const A_RF64: &[&str] = &[
    "78da0b723333f90f04e18e61ae29c56626320c0c0c551b99184040004a77443032c0405a6e8982009066044297351039",
    "260601061fcfe01029a0b8a79f9bbf67b05b081f90ed9358966666a06768a6676860c09092589208b209a4f93fe35fa6",
    "1fccef581eb0020035ec1f2d",
];
const A_AIFC: &[&str] = &[
    "78da73f30ff265608c38e1e8e9e6ec16e61ac4c0c0c0b2a821d0c1d9dfd717c896606004ca76307038f0ad71610083c4",
    "9cc4720686e0603f17a0cc040628b87af4d4a75fcf1ebd7b3d65fac40993e6ce993f6fe68cd9b36741c1ec193366ce9b",
    "3377d2e489d3a7bc7af7e8e1d3bf5f8f5c89f62eaa4e030084eb3320",
];
const A_ADX: &[&str] = &[
    "78da6b60605060166261646058e3c2c0187180f10b33030268246b3a077932a8b02b2a2a1a182a2a09092a0a310a0a08",
    "30b02b32f0fd7d73fbf4ce9d333b3b408081afffcc9dbbe7eebd7bc7c7cf2020a8a82cc2c0615a9a560e074521ce0cec",
    "41468a0cfcefeede3ebd6be58a19408d0cdc0092aa2683",
];
const A_LATM: &[&str] = &[
    "78da0180007fff56e10a200012081fe7f81ef01002630bb319b1817199897189819000130562dd4a8391352bc7af1fbd",
    "75c4b6aa4b54b4a92649dc1d080830ab978bb8d7496b5ed2f31e0ddb1e7757c9e296c199f25f3ce9ae91e6ee6ddc5b07",
    "29711d7daa6dab66caa76aacfbaab11c2b1b8ab8d9b41b3636c589b9596e59cebd89c76371571b502b3c75",
];
const A_MP2: &[&str] = &[
    "78dafbffb7e1486958586a6874de46060606a6f3ffffff3f13f85dffe19dc473bca9b7ac9f1f8acdbc55ab75ae57fbdc",
    "ec55fbcecadfbf7fbff6fbfddaf7d5bbf7beafbef70e018a6f4e3d56f39fe1dbef4d07bef037c7c9be6fbef5bdaca2bc",
    "a22cbdbcbcbc223be2cc3aebe7c7fa27d7c4cadb2c906dd3bdc36a6f6177c0de0000a0034b2e",
];
const A_SPX: &[&str] = &[
    "78daf34f4f0f66606280820db14d9b4074e10b0e06c680e082d4d40a050505433d233d430654c008c40140dc600761b3",
    "40c566e43030383022d420037f905d0cc8763132000049d20ec8",
];
const A_AWB: &[&str] = &[
    "78da0180007fff2321414d522d57420a44fbce57008ed150b68af005845fb97ee4f7db211445ce30e48cd2d69ac5309b",
    "106a204e55deed9df289708ec193b1b66af494b0a4c596a4dbe2e9c3f044eefc53b8f5ed12258414444cb8923687630b",
    "251b8e5f1dd8c33b54aa9334120746361f06a72e8738715592197dc21441e52c7f395a0d94f61e167a3d3d",
];

#[test]
fn real_files_are_named_and_read_from_their_first_bytes() {
    for (name, id, hex, says) in [
        ("a.ac3", "ac3", A_AC3, "; AC-3, 192 kbps, 44.1 kHz, mono; 5"),
        ("a.eac3", "eac3", A_EAC3, "; E-AC-3, 192 kbps, 44.1 kHz, mono"),
        ("a.dts", "dts", A_DTS, "; DTS, 768 kbps, 48 kHz, stereo"),
        ("a.thd", "truehd", A_THD, "; TrueHD, 48 kHz, stereo"),
        ("a.mlp", "mlp", A_MLP, "; MLP, 44.1 kHz, mono"),
        ("a.wv", "wavpack", A_WV, "; WavPack, 44.1 kHz, mono, 16-bit; 2000"),
        ("a.tta", "tta", A_TTA, "; True Audio, 44.1 kHz, mono, 16-bit; 2000"),
        ("a.au", "au", A_AU, "; PCM, 44.1 kHz, mono, 16-bit; 1"),
        ("a.caf", "caf", A_CAF, "; PCM, 44.1 kHz, mono, 16-bit; ; Sample"),
        ("a.rm", "realmedia", A_RM, "64 × 48; RealVideo 1, AC-3, 296 kbps, 44.1 kHz, mono, 16-bit; 2020; Sample"),
        ("a.mxf", "mxf", A_MXF, "720 × 576; MPEG-2, PCM, 48 kHz, mono, 16-bit; 2000"),
        ("a.voc", "voc", A_VOC, "; PCM, 43.478 kHz, mono, 8-bit; 23"),
        ("a.w64", "w64", A_W64, "; PCM, 44.1 kHz, mono, 16-bit; 1"),
        ("a.rf64", "rf64", A_RF64, "; PCM, 44.1 kHz, mono, 16-bit; 1"),
        ("a.aifc", "aifc", A_AIFC, "; A-law, 44.1 kHz, mono, 8-bit; 2000"),
        ("a.adx", "adx", A_ADX, "; CRI ADX ADPCM, 44.1 kHz, mono; 2001"),
        ("a.latm", "latm", A_LATM, "; AAC-LC, 44.1 kHz, mono; 23"),
        ("a.mp2", "mp2", A_MP2, "; MP2, 128 kbps, 44.1 kHz, mono; 8"),
        ("a.spx", "speex", A_SPX, "; Speex, 16 kHz, mono"),
        ("a.awb", "amrwb", A_AWB, "; AMR-WB, 16 kHz, mono; 40"),
    ] {
        let (found, said) = facts(name, &sample(hex));
        assert_eq!((found.as_str(), said.as_str()), (id, says), "{name}");
    }
}

/// A chunk: its tag, its length (big-endian or little), its bytes, padded even.
fn ck(tag: &[u8], body: &[u8], big: bool) -> Vec<u8> {
    let n = body.len() as u32;
    let mut out = [tag, &if big { n.to_be_bytes() } else { n.to_le_bytes() }, body].concat();
    out.resize(out.len() + (body.len() & 1), 0);
    out
}

/// Fields laid at their offsets in `len` zero bytes.
fn header(len: usize, fields: &[(usize, &[u8])]) -> Vec<u8> {
    let mut b = vec![0u8; len];
    for (at, v) in fields {
        b[*at..*at + v.len()].copy_from_slice(v);
    }
    b
}

fn built() -> Vec<(&'static str, &'static str, Vec<u8>, &'static str)> {
    let (l, b) = (|x: u32| x.to_le_bytes(), |x: u32| x.to_be_bytes());
    // A DSD stream: stereo, 2.8224 MHz, a second of it.
    let dsf = header(
        92,
        &[
            (0, b"DSD "),
            (4, &[28]),
            (28, b"fmt "),
            (32, &[52]),
            (40, &l(1)),
            (52, &l(2)),
            (56, &l(2_822_400)),
            (60, &l(1)),
            (64, &l(2_822_400)),
            (80, b"data"),
        ],
    );
    // An Amiga voice: 8 kHz, a name, 8000 samples.
    let vhdr = header(20, &[(12, &[0x1f, 0x40]), (14, &[1, 0])]);
    let svx = [
        b"FORM\0\0\0\x008SVX".to_vec(),
        ck(b"VHDR", &vhdr, true),
        ck(b"NAME", b"Sample", true),
        b"BODY".to_vec(),
        b(8000).to_vec(),
    ]
    .concat();
    let sph = b"NIST_1A\n   1024\nsample_rate -i 16000\nchannel_count -i 1\nsample_count -i 32000\nsample_n_bytes -i 2\nsample_coding -s3 pcm\nend_head\n".to_vec();
    let avr = header(128, &[(0, b"2BIT"), (4, b"Sample"), (14, &[0, 16]), (22, &b(22050)), (26, &b(22050))]);
    let mut vag = header(48, &[(0, b"VAGp"), (12, &b(1600)), (16, &b(22050)), (32, b"Sample")]);
    vag.resize(48 + 1600, 0);
    // BRSTM: the header points at HEAD, HEAD at its stream information.
    let brstm = header(
        0x80,
        &[
            (0, b"RSTM\xfe\xff\x01\0"),
            (0x10, &b(0x40)),
            (0x40, b"HEAD"),
            (0x4c, &b(0x18)),
            (0x60, &[2, 1, 2, 0, 0xac, 0x44]),
            (0x68, &b(44100)),
            (0x6c, &b(88200)),
        ],
    );
    // Monkey's Audio 3.99: a descriptor of 52 bytes, then the header.
    let ape = header(
        76,
        &[
            (0, b"MAC "),
            (4, &[0x96, 0x0f]),
            (8, &l(52)),
            (56, &l(294_912)),
            (60, &l(1000)),
            (64, &l(1)),
            (68, &[16, 0, 2, 0]),
            (72, &l(44100)),
        ],
    );
    let mpc = header(32, &[(0, b"MP+\x07"), (4, &l(100))]);
    let gsm: Vec<u8> = (0..8 * 33).map(|i| if i % 33 == 0 { 0xd8 } else { 0x55 }).collect();
    vec![
        ("a.dsf", "dsf", dsf, "; DSD, 2822.4 kHz, stereo, 1-bit; 1000"),
        ("a.8svx", "svx8", svx, "; PCM, 8 kHz, mono, 8-bit; 1000; Sample"),
        ("a.sph", "sph", sph, "; PCM, 16 kHz, mono, 16-bit; 2000"),
        ("a.avr", "avr", avr, "; PCM, 22.05 kHz, mono, 16-bit; 1000; Sample"),
        ("a.vag", "vag", vag, "; PlayStation ADPCM, 22.05 kHz, mono; 126; Sample"),
        ("a.brstm", "brstm", brstm, "; Nintendo DSP ADPCM, 44.1 kHz, stereo; 2000"),
        ("a.ape", "ape", ape, "; Monkey's Audio 3.99, 44.1 kHz, stereo, 16-bit; 22"),
        ("a.mpc", "musepack", mpc, "; Musepack SV7, 44.1 kHz, stereo; 2612"),
        ("a.gsm", "gsm", gsm, "; GSM 06.10, 13 kbps, 8 kHz, mono; 160"),
    ]
}

#[test]
fn built_headers_say_what_was_put_in_them() {
    for (name, id, bytes, says) in built() {
        let (found, said) = facts(name, &bytes);
        assert_eq!((found.as_str(), said.as_str()), (id, says), "{name}");
        // The content names it, whatever the file is called.
        assert_eq!(crate::detect::detect_name(&bytes, "x.bin").format.id, id, "{name}");
    }
    // A name alone is no header: nothing is said of other bytes.
    let (id, said) = facts("a.vag", &[0x80; 64]);
    assert_eq!((id.as_str(), said.as_str()), ("vag", ""));
}

#[test]
fn a_kind_of_a_core_container_is_named_by_its_content() {
    let id = |bytes: &[u8], name: &str| crate::detect::detect_name(bytes, name).format.id;
    let ftyp = |brand: &[u8]| [b"\0\0\0\x18ftyp", brand, &[0; 12][..]].concat();
    assert_eq!(id(&ftyp(b"3g2a"), "a.bin"), "3g2");
    assert_eq!(id(&ftyp(b"M4V "), "a.mp4"), "m4v");
    assert_eq!(id(&ftyp(b"f4v "), "a.bin"), "f4v");
    // A plain MP4 brand under the name: the name says which kind.
    assert_eq!(id(&ftyp(b"isom"), "a.m4v"), "m4v");
    assert_eq!(id(&ftyp(b"isom"), "a.mp4"), "mp4");
    let page = |body: &[u8]| [b"OggS\0\x02", &[0; 20][..], &[1, body.len() as u8], body].concat();
    assert_eq!(id(&page(b"Speex   1.2"), "a.ogg"), "speex");
    assert_eq!(id(&page(b"\x01video\0\0\0XVID"), "a.ogg"), "ogm");
    assert_eq!(id(&page(b"\x01vorbis"), "a.ogg"), "ogg");
    assert_eq!(id(b"#!AMR-WB\n\x04", "a.amr"), "amrwb");
    assert_eq!(id(b"FORM\0\0\0\x04AIFC", "a.aiff"), "aifc");
}

#[test]
fn a_riff_midi_is_its_midi_file() {
    let mid = b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x0c\0\xc0\x05\0\x90\x3c\x40\x87\x40\x3c\0\0\xff\x2f\0";
    let rmi = [b"RIFF\0\0\0\0RMID".to_vec(), ck(b"data", mid, false)].concat();
    assert_eq!(crate::detect::detect_name(&rmi, "a.wav").format.id, "rmi");
    let f = crate::scratch::file("a.rmi", &rmi);
    let doc = crate::media::read(&f, Some("rmi")).unwrap();
    assert_eq!(doc.summary, "RIFF MIDI · 0:01 · 1 track");
    let Body::Unsupported { preview: Some(table), .. } = doc.body else { panic!("no tracks") };
    assert!(matches!(*table, Body::Table { ref rows, .. } if rows[0][2] == "Electric Piano 2"));
}

#[test]
fn a_soundfont_lists_its_presets() {
    let name = |s: &str, len: usize| header(len, &[(0, s.as_bytes())]);
    let preset = |s: &str, n: u8, bank: u8| header(38, &[(0, s.as_bytes()), (20, &[n, 0, bank, 0])]);
    let list = |kind: &[u8], body: &[u8]| ck(b"LIST", &[kind, body].concat(), false);
    let pdta = [
        ck(
            b"phdr",
            &[preset("Strings", 48, 0), preset("Piano", 0, 0), preset("Kit", 0, 128), preset("EOP", 0, 0)].concat(),
            false,
        ),
        ck(b"inst", &[name("a", 22), name("EOI", 22)].concat(), false),
        ck(b"shdr", &[name("s1", 46), name("s2", 46), name("EOS", 46)].concat(), false),
    ]
    .concat();
    let b = [
        b"RIFF\0\0\0\0sfbk".to_vec(),
        list(b"INFO", &[ck(b"ifil", &[2, 0, 1, 0], false), ck(b"INAM", b"Bank\0\0", false)].concat()),
        list(b"sdta", &ck(b"smpl", &[0; 8], false)),
        list(b"pdta", &pdta),
    ]
    .concat();
    assert_eq!(crate::detect::detect_name(&b, "a.sf2").format.id, "sf2");
    let f = crate::scratch::file("a.sf2", &b);
    let doc = crate::media::read(&f, Some("sf2")).unwrap();
    assert_eq!(doc.summary, "SoundFont bank · 3 presets · 2 samples");
    let get = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
    assert_eq!((get("name"), get("version"), get("instruments")), (Some("Bank"), Some("2.01"), Some("1")));
    let Body::Table { rows, .. } = &doc.body else { panic!("no table") };
    assert_eq!(rows, &[["0", "0", "Piano"], ["0", "48", "Strings"], ["128", "0", "Kit"]]);
}

#[test]
fn an_sfz_lists_its_regions_with_what_they_inherit() {
    let text = "// a piano\n<control> default_path=samples/\n<group> lovel=1 hivel=127\n\
                <region> sample=piano C4.wav lokey=58 hikey=62 pitch_keycenter=60\n<region> sample=b.wav key=64\n";
    assert_eq!(crate::detect::detect_name(text.as_bytes(), "a.sfz").format.id, "sfz");
    assert_eq!(crate::detect::detect_name(text.as_bytes(), "a.txt").format.id, "sfz");
    let f = crate::scratch::file("a.sfz", text);
    let doc = crate::media::read(&f, Some("sfz")).unwrap();
    assert_eq!(doc.summary, "SFZ instrument · 2 regions · 2 samples");
    let Body::Table { rows, .. } = &doc.body else { panic!("no table") };
    assert_eq!(rows, &[["piano C4.wav", "58–62", "1–127", "60"], ["b.wav", "64", "1–127", ""]]);
    assert!(doc.meta.iter().any(|m| m.k == "sample folder" && m.v == "samples/"));
}

#[test]
fn a_cd_track_stub_says_where_the_track_is() {
    let fmt = header(24, &[(0, &[1, 0, 3, 0]), (16, &[0, 2, 10, 0]), (20, &[37, 30, 3, 0])]);
    let b = [b"RIFF\0\0\0\0CDDA".to_vec(), ck(b"fmt ", &fmt, false)].concat();
    assert_eq!(crate::detect::detect_name(&b, "Track03.cda").format.id, "cda");
    let f = crate::scratch::file("Track03.cda", &b);
    let doc = crate::media::read(&f, Some("cda")).unwrap();
    assert_eq!(doc.summary, "CD audio track stub · track 3 · 3:30.49");
    assert!(doc.meta.iter().any(|m| m.k == "starts at" && m.v == "10:02.00"));
    assert!(matches!(doc.body, Body::Unsupported { .. }));
}

#[test]
fn hostile_bytes_never_panic() {
    const IDS: [&str; 36] = [
        "ac3",
        "eac3",
        "wavpack",
        "ape",
        "musepack",
        "tta",
        "au",
        "caf",
        "realmedia",
        "mxf",
        "dsf",
        "voc",
        "w64",
        "rf64",
        "svx8",
        "gsm",
        "dts",
        "truehd",
        "mlp",
        "latm",
        "amrwb",
        "adx",
        "brstm",
        "sph",
        "avr",
        "vag",
        "mp2",
        "rmi",
        "midi",
        "aifc",
        "speex",
        "ogm",
        "3g2",
        "m4v",
        "f4v",
        "mp4",
    ];
    let real = [A_AC3, A_EAC3, A_DTS, A_THD, A_MLP, A_WV, A_TTA, A_AU, A_CAF, A_RM, A_MXF, A_VOC, A_W64, A_ADX, A_LATM];
    let all = real.iter().map(|hex| sample(hex)).chain(built().into_iter().map(|s| s.2));
    let f = crate::scratch::file("h.bin", b"");
    for whole in all {
        let whole = &whole[..whole.len().min(140)];
        for n in 0..=whole.len() {
            // Cut short, then with its lengths turned to all ones.
            for turn in 0..2 {
                let mut b = whole[..n].to_vec();
                if turn == 1 {
                    b.iter_mut().skip(6).step_by(3).for_each(|x| *x = 0xff);
                }
                std::fs::write(&*f, &b).unwrap();
                let mut file = File::open(&*f).unwrap();
                _ = (magic(&b), text(&String::from_utf8_lossy(&b)));
                for id in IDS {
                    _ = (refine(id, &b), probe(&mut file, id, &b, b.len() as u64), detail(&mut file, id, &b));
                }
                for id in ["sf2", "sfz", "cda"] {
                    _ = read(&f, id);
                }
            }
        }
    }
}

/// A continuation block carries the last block's sound on, at that
/// block's own pace: 16-bit stereo is four bytes a sample, not one.
#[test]
fn a_voc_goes_on_at_its_last_blocks_pace() {
    let mut b = b"Creative Voice File\x1a\x1a\x00\x14\x01\x1f\x11".to_vec();
    // Type 9: 8 kHz, 16-bit, stereo, PCM; half a second of it.
    b.extend([9, 0x8c, 0x3e, 0, 0x40, 0x1f, 0, 0, 16, 2, 4, 0, 0, 0, 0, 0]);
    b.resize(b.len() + 16_000, 0);
    // Type 2: one second more.
    b.extend([2, 0x00, 0x7d, 0]);
    b.resize(b.len() + 32_000, 0);
    b.push(0);
    let p = crate::scratch::file("a.voc", &b);
    let info = voc(&mut File::open(&*p).unwrap(), &b).unwrap();
    assert_eq!((info.ms, info.channels, info.bits), (1500, 2, 16));
}
