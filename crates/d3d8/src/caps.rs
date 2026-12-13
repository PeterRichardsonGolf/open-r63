//! The adapter identity and `D3DCAPS8` the game saw under the Proton oracle (DXVK), so it takes
//! the same code paths.

fn put(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn putf(b: &mut [u8], off: usize, v: f32) {
    put(b, off, v.to_bits());
}

/// `D3DADAPTER_IDENTIFIER8` (1068 bytes). This is the adapter the original game expects: it takes
/// its Intel-specific path on this identity, so we report it for parity.
pub fn adapter_identifier() -> Vec<u8> {
    let mut b = vec![0u8; 1068];
    let driver = b"igdumdim32.dll";
    b[..driver.len()].copy_from_slice(driver);
    let desc = b"Intel(R) HD Graphics 4000";
    b[512..512 + desc.len()].copy_from_slice(desc);
    // DriverVersion: product 9, version 21, subversion 101, build 4577.
    put(&mut b, 1024, (101 << 16) | 4577);
    put(&mut b, 1028, (9 << 16) | 21);
    put(&mut b, 1032, 0x8086); // VendorId
    put(&mut b, 1036, 0x0162); // DeviceId
    b
}

/// `D3DCAPS8` (212 bytes).
pub fn device_caps() -> Vec<u8> {
    let mut b = vec![0u8; 212];
    put(&mut b, 0, 1); // DeviceType = HAL
    put(&mut b, 12, 0x0008_0000 | 0x0002_0000 | 0x2000_0000); // Caps2: windowed, gamma, dynamic textures
    put(&mut b, 20, 0x8000_0000 | 1); // PresentationIntervals: IMMEDIATE | ONE
    put(&mut b, 24, 1); // CursorCaps: COLOR
    // DevCaps: system/video memory execute and textures, TL vertices, DrawPrimitives2(Ex),
    // hardware T&L and rasterization, pure device. No TEXTURENONLOCALVIDMEM ("no AGP").
    put(
        &mut b,
        28,
        0x10 | 0x20
            | 0x40
            | 0x80
            | 0x100
            | 0x200
            | 0x400
            | 0x800
            | 0x2000
            | 0x8000
            | 0x1_0000
            | 0x2_0000
            | 0x8_0000
            | 0x10_0000,
    );
    put(&mut b, 32, 0x2 | 0x4 | 0x10 | 0x20 | 0x40 | 0x80 | 0x100); // PrimitiveMiscCaps
    // RasterCaps: dither, z test, fog vertex/table, mip LOD bias, z bias, anisotropy, w/z fog.
    put(
        &mut b,
        36,
        0x1 | 0x10 | 0x80 | 0x100 | 0x2000 | 0x4000 | 0x2_0000 | 0x10_0000 | 0x20_0000,
    );
    put(&mut b, 40, 0xFF); // ZCmpCaps
    put(&mut b, 44, 0x1FFF); // SrcBlendCaps
    put(&mut b, 48, 0x1FFF); // DestBlendCaps
    put(&mut b, 52, 0xFF); // AlphaCmpCaps
    put(&mut b, 56, 0x8 | 0x200 | 0x4000 | 0x8_0000); // ShadeCaps
    put(&mut b, 60, 0x1 | 0x4 | 0x400 | 0x800 | 0x4000 | 0x1_0000); // TextureCaps
    let filters =
        0x100 | 0x200 | 0x400 | 0x1_0000 | 0x2_0000 | 0x100_0000 | 0x200_0000 | 0x400_0000;
    put(&mut b, 64, filters); // TextureFilterCaps (trilinear, anisotropic)
    put(&mut b, 68, filters);
    put(&mut b, 72, filters);
    put(&mut b, 76, 0x3F); // TextureAddressCaps
    put(&mut b, 80, 0x3F);
    put(&mut b, 84, 0x1F); // LineCaps
    put(&mut b, 88, 16384); // MaxTextureWidth
    put(&mut b, 92, 16384);
    put(&mut b, 96, 2048); // MaxVolumeExtent
    put(&mut b, 100, 8192); // MaxTextureRepeat
    put(&mut b, 104, 16384); // MaxTextureAspectRatio
    put(&mut b, 108, 16); // MaxAnisotropy
    putf(&mut b, 112, 1e10); // MaxVertexW
    putf(&mut b, 116, -32768.0); // GuardBand
    putf(&mut b, 120, -32768.0);
    putf(&mut b, 124, 32768.0);
    putf(&mut b, 128, 32768.0);
    put(&mut b, 136, 0xFF); // StencilCaps
    put(&mut b, 140, 8 | 0x8_0000 | 0x10_0000); // FVFCaps: 8 texcoords
    put(&mut b, 144, 0x03FF_FFFF); // TextureOpCaps: all D3D8 ops
    put(&mut b, 148, 8); // MaxTextureBlendStages
    put(&mut b, 152, 8); // MaxSimultaneousTextures
    put(&mut b, 156, 0x1 | 0x2 | 0x8 | 0x10 | 0x20 | 0x40); // VertexProcessingCaps
    put(&mut b, 160, 8); // MaxActiveLights
    put(&mut b, 164, 8); // MaxUserClipPlanes
    put(&mut b, 168, 4); // MaxVertexBlendMatrices
    put(&mut b, 172, 8);
    putf(&mut b, 176, 256.0); // MaxPointSize
    put(&mut b, 180, 5_592_405); // MaxPrimitiveCount
    put(&mut b, 184, 16_777_215); // MaxVertexIndex
    put(&mut b, 188, 16); // MaxStreams
    put(&mut b, 192, 1024); // MaxStreamStride
    put(&mut b, 196, 0xFFFE_0101); // VertexShaderVersion 1.1
    put(&mut b, 200, 256); // MaxVertexShaderConst
    put(&mut b, 204, 0xFFFF_0104); // PixelShaderVersion 1.4
    putf(&mut b, 208, 8.0); // MaxPixelShaderValue
    b
}
