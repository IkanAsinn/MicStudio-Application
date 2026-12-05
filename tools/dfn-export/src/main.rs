//! Ekspor bobot DeepFilterNet3 low-latency (DFN3-LL) dari ONNX ke format
//! MSDFN yang dibaca crate `dfn`. Alat pengembang, dijalankan sekali di PC
//! pengembang; tidak ikut aplikasi.
//!
//! Masukan: folder hasil ekstrak `models/DeepFilterNet3_ll_onnx.tar.gz` dari
//! repo resmi DeepFilterNet (tag v0.5.6; kode dan bobot MIT/Apache-2.0), berisi
//! `enc.onnx`, `erb_dec.onnx`, `df_dec.onnx`. Hash SHA-256 tiap berkas
//! diperiksa agar nama tensor ONNX di tabel bawah pasti cocok.
//!
//! Format MSDFN (little-endian):
//! `"MSDFN01\0"`, u32 jumlah tensor, lalu per tensor: u8 panjang nama, nama
//! UTF-8, u8 jumlah dimensi, u32 per dimensi, data f32.
//!
//! Pemakaian: `dfn-export <folder-export> <keluar.msdfn>`

use std::io::Write;

use sha2::{Digest, Sha256};
use tract_onnx::pb::{self, tensor_proto::DataType};
use tract_onnx::prelude::*;

const HASHES: [(&str, &str); 3] = [
    (
        "enc.onnx",
        "c881c5aa9b43c1c1842a323cea1a4ece78cb23f98b856aa3fc743118a93c1ffb",
    ),
    (
        "erb_dec.onnx",
        "b43b7d841cf3df9069fa35063f1b0e42b165e94e4198cbfbf1b0d45c9d9f8e31",
    ),
    (
        "df_dec.onnx",
        "fd5d9e15cbbd66f8ffe995bba8300ff720cb20da9f5b6a962500a6fc38ca226c",
    ),
];

/// (berkas, nama ONNX: initializer atau keluaran node Constant, nama MSDFN).
const MAP: &[(&str, &str, &str)] = &[
    ("enc.onnx", "onnx::Conv_375", "enc.erb_conv0.w"),
    ("enc.onnx", "onnx::Conv_376", "enc.erb_conv0.b"),
    ("enc.onnx", "erb_conv1.1.weight", "enc.erb_conv1.dw"),
    ("enc.onnx", "onnx::Conv_378", "enc.erb_conv1.pw"),
    ("enc.onnx", "onnx::Conv_379", "enc.erb_conv1.pb"),
    ("enc.onnx", "erb_conv2.1.weight", "enc.erb_conv2.dw"),
    ("enc.onnx", "onnx::Conv_381", "enc.erb_conv2.pw"),
    ("enc.onnx", "onnx::Conv_382", "enc.erb_conv2.pb"),
    ("enc.onnx", "erb_conv3.1.weight", "enc.erb_conv3.dw"),
    ("enc.onnx", "onnx::Conv_384", "enc.erb_conv3.pw"),
    ("enc.onnx", "onnx::Conv_385", "enc.erb_conv3.pb"),
    ("enc.onnx", "df_conv0.1.weight", "enc.df_conv0.dw"),
    ("enc.onnx", "onnx::Conv_387", "enc.df_conv0.pw"),
    ("enc.onnx", "onnx::Conv_388", "enc.df_conv0.pb"),
    ("enc.onnx", "df_conv1.1.weight", "enc.df_conv1.dw"),
    ("enc.onnx", "onnx::Conv_390", "enc.df_conv1.pw"),
    ("enc.onnx", "onnx::Conv_391", "enc.df_conv1.pb"),
    ("enc.onnx", "df_fc_emb.0.weight", "enc.df_fc_emb"),
    ("enc.onnx", "emb_gru.linear_in.0.weight", "enc.lin_in"),
    ("enc.onnx", "emb_gru.linear_out.0.weight", "enc.lin_out"),
    ("enc.onnx", "/emb_gru/Constant_3_output_0", "enc.gru0.w"),
    ("enc.onnx", "/emb_gru/Constant_4_output_0", "enc.gru0.r"),
    ("enc.onnx", "/emb_gru/Constant_5_output_0", "enc.gru0.b"),
    ("enc.onnx", "onnx::MatMul_450", "enc.lsnr.w"),
    ("enc.onnx", "lsnr_fc.0.bias", "enc.lsnr.b"),
    ("erb_dec.onnx", "emb_gru.linear_in.0.weight", "erb.lin_in"),
    ("erb_dec.onnx", "emb_gru.linear_out.0.weight", "erb.lin_out"),
    ("erb_dec.onnx", "/emb_gru/Constant_3_output_0", "erb.gru0.w"),
    ("erb_dec.onnx", "/emb_gru/Constant_4_output_0", "erb.gru0.r"),
    ("erb_dec.onnx", "/emb_gru/Constant_5_output_0", "erb.gru0.b"),
    ("erb_dec.onnx", "/emb_gru/Constant_9_output_0", "erb.gru1.w"),
    ("erb_dec.onnx", "/emb_gru/Constant_10_output_0", "erb.gru1.r"),
    ("erb_dec.onnx", "/emb_gru/Constant_11_output_0", "erb.gru1.b"),
    ("erb_dec.onnx", "onnx::Conv_335", "erb.conv3p.w"),
    ("erb_dec.onnx", "onnx::Conv_336", "erb.conv3p.b"),
    ("erb_dec.onnx", "convt3.1.weight", "erb.convt3.dw"),
    ("erb_dec.onnx", "onnx::Conv_338", "erb.convt3.pw"),
    ("erb_dec.onnx", "onnx::Conv_339", "erb.convt3.pb"),
    ("erb_dec.onnx", "onnx::Conv_341", "erb.conv2p.w"),
    ("erb_dec.onnx", "onnx::Conv_342", "erb.conv2p.b"),
    ("erb_dec.onnx", "convt2.0.weight", "erb.convt2.dw"),
    ("erb_dec.onnx", "onnx::Conv_344", "erb.convt2.pw"),
    ("erb_dec.onnx", "onnx::Conv_345", "erb.convt2.pb"),
    ("erb_dec.onnx", "onnx::Conv_347", "erb.conv1p.w"),
    ("erb_dec.onnx", "onnx::Conv_348", "erb.conv1p.b"),
    ("erb_dec.onnx", "convt1.0.weight", "erb.convt1.dw"),
    ("erb_dec.onnx", "onnx::Conv_350", "erb.convt1.pw"),
    ("erb_dec.onnx", "onnx::Conv_351", "erb.convt1.pb"),
    ("erb_dec.onnx", "onnx::Conv_353", "erb.conv0p.w"),
    ("erb_dec.onnx", "onnx::Conv_354", "erb.conv0p.b"),
    ("erb_dec.onnx", "onnx::Conv_356", "erb.conv0_out.w"),
    ("erb_dec.onnx", "onnx::Conv_357", "erb.conv0_out.b"),
    ("df_dec.onnx", "df_convp.1.weight", "df.convp.dw"),
    ("df_dec.onnx", "onnx::Conv_335", "df.convp.pw"),
    ("df_dec.onnx", "onnx::Conv_336", "df.convp.pb"),
    ("df_dec.onnx", "df_gru.linear_in.0.weight", "df.lin_in"),
    ("df_dec.onnx", "onnx::GRU_358", "df.gru0.w"),
    ("df_dec.onnx", "onnx::GRU_359", "df.gru0.r"),
    ("df_dec.onnx", "onnx::GRU_360", "df.gru0.b"),
    ("df_dec.onnx", "onnx::GRU_378", "df.gru1.w"),
    ("df_dec.onnx", "onnx::GRU_379", "df.gru1.r"),
    ("df_dec.onnx", "onnx::GRU_380", "df.gru1.b"),
    ("df_dec.onnx", "onnx::GRU_398", "df.gru2.w"),
    ("df_dec.onnx", "onnx::GRU_399", "df.gru2.r"),
    ("df_dec.onnx", "onnx::GRU_400", "df.gru2.b"),
    ("df_dec.onnx", "df_skip.weight", "df.skip"),
    ("df_dec.onnx", "df_out.0.weight", "df.out"),
];

fn floats(t: &pb::TensorProto) -> Vec<f32> {
    assert_eq!(t.data_type, DataType::Float as i32, "{} bukan f32", t.name);
    if t.raw_data.is_empty() {
        t.float_data.clone()
    } else {
        t.raw_data
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect()
    }
}

/// Semua tensor f32 di graf: initializer dan nilai node Constant.
fn tensors(g: &pb::GraphProto) -> Vec<(String, Vec<i64>, Vec<f32>)> {
    let mut v: Vec<_> = g
        .initializer
        .iter()
        .filter(|t| t.data_type == DataType::Float as i32)
        .map(|t| (t.name.clone(), t.dims.clone(), floats(t)))
        .collect();
    for n in g.node.iter().filter(|n| n.op_type == "Constant") {
        for at in &n.attribute {
            if let Some(t) = &at.t {
                if t.data_type == DataType::Float as i32 {
                    v.push((n.output[0].clone(), t.dims.clone(), floats(t)));
                }
            }
        }
    }
    v
}

fn main() -> TractResult<()> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 3 {
        eprintln!("pemakaian: dfn-export <folder-export> <keluar.msdfn>");
        std::process::exit(2);
    }
    let dir = std::path::Path::new(&a[1]);
    let mut graphs = Vec::new();
    for (file, hash) in HASHES {
        let bytes = std::fs::read(dir.join(file))?;
        let got = format!("{:x}", Sha256::digest(&bytes));
        if got != hash {
            eprintln!("{file}: SHA-256 {got} tidak cocok (harus {hash})");
            std::process::exit(1);
        }
        let m = tract_onnx::onnx().proto_model_for_read(&mut bytes.as_slice())?;
        graphs.push((file, tensors(m.graph.as_ref().expect("graf"))));
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"MSDFN01\0");
    out.extend_from_slice(&(MAP.len() as u32).to_le_bytes());
    let mut total = 0usize;
    for (file, onnx_name, name) in MAP {
        let ts = &graphs.iter().find(|(f, _)| f == file).expect("berkas").1;
        let (_, dims, data) = ts
            .iter()
            .find(|(n, _, _)| n == onnx_name)
            .unwrap_or_else(|| panic!("{file}: {onnx_name} tidak ada"));
        assert!(data.iter().all(|x| x.is_finite()), "{name}: nilai tidak hingga");
        let n: i64 = dims.iter().product();
        assert_eq!(n as usize, data.len(), "{name}");
        out.push(name.len() as u8);
        out.extend_from_slice(name.as_bytes());
        out.push(dims.len() as u8);
        for d in dims {
            out.extend_from_slice(&(*d as u32).to_le_bytes());
        }
        for x in data {
            out.extend_from_slice(&x.to_le_bytes());
        }
        total += data.len();
        println!("{name:<20} {dims:?}");
    }
    std::fs::File::create(&a[2])?.write_all(&out)?;
    println!(
        "{} tensor, {} parameter, {} byte -> {}",
        MAP.len(),
        total,
        out.len(),
        a[2]
    );
    println!("SHA-256 {:x}", Sha256::digest(&out));
    Ok(())
}
