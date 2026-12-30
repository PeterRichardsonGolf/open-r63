//! What the FPS counter adds to a frame.

use super::*;

/// What the shown counter adds to a frame: the window pass at 1920x1080 with and without it,
/// in turns, each waited for. Run alone, in a release build, with `--ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn the_counters_cost_per_frame() {
    let (w, h) = (1920, 1080);
    let mut r = WgpuRenderer::new_offscreen(w, h).expect("GPU");
    let target = r.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("window"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: COLOR,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let sampler = r.device.create_sampler(&Default::default());
    let blit = PanelBlit::new(&r.device, COLOR, &sampler);
    let img = Image {
        w: 130,
        h: 17,
        rgba: vec![128; 130 * 17 * 4],
    };
    r.set_counter(Some(&img), 1720, 80);
    // Microseconds: recording and submitting, and until the GPU is done.
    let mut us = [[Vec::new(), Vec::new()], [Vec::new(), Vec::new()]];
    for n in 0..20_000 {
        let with = n % 2;
        let t = std::time::Instant::now();
        let mut enc = r.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("window"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if with == 1 {
                r.panels.draw(&r.device, &blit, &mut pass, (w, h));
            }
        }
        r.queue.submit([enc.finish()]);
        us[with][0].push(t.elapsed().as_secs_f64() * 1e6);
        r.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        us[with][1].push(t.elapsed().as_secs_f64() * 1e6);
    }
    for (what, i) in [("record and submit", 0), ("until the GPU is done", 1)] {
        let mut p50 = |with: usize| {
            us[with][i].sort_by(f64::total_cmp);
            us[with][i][us[with][i].len() / 2]
        };
        let (off, on) = (p50(0), p50(1));
        println!(
            "{what}: {off:.1} us without, {on:.1} us with, {:+.1}",
            on - off
        );
    }
}
