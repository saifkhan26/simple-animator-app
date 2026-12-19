// The art stack: the canvas's artwork drawn off-screen, layer by layer, when
// a layer on show has a blend mode — then laid on the window in one go, so a
// blend mixes with the art alone and never with the paper under it.
//
// Appended to canvas_gpu.wgsl, whose vertex shader and gamma-space texture
// read it shares, after a line that sets MODE:
//     const MODE: u32 = <BlendMode::shader_index>u;
//
// The off-screen texture is Rgba8Unorm: premultiplied, gamma, as the CPU
// compositor works, so a blend comes out as an export of it does.

// A copy of the stack so far, under the quad being blended: what it mixes
// with. Read texel for texel at the fragment's own pixel.
@group(2) @binding(0) var r_backdrop: texture_2d<f32>;

// A Normal layer: premultiplied over, by the pipeline's blend state.
@fragment
fn fs_stack_normal(in: VertexOutput) -> @location(0) vec4<f32> {
    return in.color * sample_gamma(in.tex_coord);
}

fn unmultiplied(c: vec4<f32>) -> vec3<f32> {
    if c.a <= 0.0 {
        return vec3<f32>(0.0);
    }
    return clamp(c.rgb / c.a, vec3<f32>(0.0), vec3<f32>(1.0));
}

// The mixes' helpers, each as its namesake in doc/blend.rs.

fn screen_channel(cb: f32, cs: f32) -> f32 {
    return cb + cs - cb * cs;
}

fn hard_light(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        return 2.0 * cb * cs;
    }
    return screen_channel(cb, 2.0 * cs - 1.0);
}

fn burn(cb: f32, cs: f32) -> f32 {
    if cb >= 1.0 {
        return 1.0;
    }
    if 1.0 - cb >= cs {
        return 0.0;
    }
    return 1.0 - (1.0 - cb) / cs;
}

fn dodge(cb: f32, cs: f32) -> f32 {
    if cb <= 0.0 {
        return 0.0;
    }
    if cb >= 1.0 - cs {
        return 1.0;
    }
    return cb / (1.0 - cs);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

fn lowest(c: vec3<f32>) -> f32 {
    return min(min(c.r, c.g), c.b);
}

fn highest(c: vec3<f32>) -> f32 {
    return max(max(c.r, c.g), c.b);
}

fn spread(c: vec3<f32>) -> f32 {
    return highest(c) - lowest(c);
}

fn with_spread(c: vec3<f32>, s: f32) -> vec3<f32> {
    let was = spread(c);
    if was <= 0.0 {
        return vec3<f32>(0.0);
    }
    return (c - vec3<f32>(lowest(c))) * s / was;
}

fn with_luma(c: vec3<f32>, l: f32) -> vec3<f32> {
    let moved = c + vec3<f32>(l - luma(c));
    let lo = lowest(moved);
    let hi = highest(moved);
    var k = 1.0;
    if lo < 0.0 {
        k = min(k, l / (l - lo));
    }
    if hi > 1.0 {
        k = min(k, (1.0 - l) / (hi - l));
    }
    return clamp(vec3<f32>(l) + (moved - vec3<f32>(l)) * k, vec3<f32>(0.0), vec3<f32>(1.0));
}

// `BlendMode::mix` in doc/blend.rs, case for case: one channel of the layer,
// cs, mixed with the same channel under it, cb, both unmultiplied.
fn mix_channel(cb: f32, cs: f32) -> f32 {
    switch MODE {
        // Multiply
        case 1u: {
            return cb * cs;
        }
        // Screen
        case 2u: {
            return screen_channel(cb, cs);
        }
        // Add (Linear Dodge)
        case 3u: {
            return min(cb + cs, 1.0);
        }
        // Overlay: hard light with the layers swapped.
        case 4u: {
            return hard_light(cs, cb);
        }
        // Darken
        case 5u: {
            return min(cb, cs);
        }
        // Color Burn
        case 6u: {
            return burn(cb, cs);
        }
        // Linear Burn
        case 7u: {
            return max(cb + cs - 1.0, 0.0);
        }
        // Lighten
        case 9u: {
            return max(cb, cs);
        }
        // Color Dodge
        case 10u: {
            return dodge(cb, cs);
        }
        // Soft Light
        case 12u: {
            if cs <= 0.5 {
                return cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb);
            }
            return cb + (2.0 * cs - 1.0) * (sqrt(cb) - cb);
        }
        // Hard Light
        case 13u: {
            return hard_light(cb, cs);
        }
        // Vivid Light
        case 14u: {
            if cs <= 0.5 {
                return burn(cb, 2.0 * cs);
            }
            return dodge(cb, 2.0 * cs - 1.0);
        }
        // Linear Light
        case 15u: {
            return clamp(cb + 2.0 * cs - 1.0, 0.0, 1.0);
        }
        // Pin Light
        case 16u: {
            return max(min(cb, 2.0 * cs), 2.0 * cs - 1.0);
        }
        // Hard Mix: on past HARD_MIX_AT, half a level over 1.
        case 17u: {
            if cb + cs > 1.0 + 0.5 / 255.0 {
                return 1.0;
            }
            return 0.0;
        }
        // Difference
        case 18u: {
            return abs(cb - cs);
        }
        // Exclusion
        case 19u: {
            return cb + cs - 2.0 * cb * cs;
        }
        // Subtract
        case 20u: {
            return max(cb - cs, 0.0);
        }
        // Divide
        case 21u: {
            if cb <= 0.0 {
                return 0.0;
            }
            if cb >= cs {
                return 1.0;
            }
            return cb / cs;
        }
        default: {
            return cs;
        }
    }
}

// `BlendMode::mix_rgb` in doc/blend.rs, case for case: the whole colour.
fn mix_rgb(cb: vec3<f32>, cs: vec3<f32>) -> vec3<f32> {
    switch MODE {
        // Darker Color
        case 8u: {
            if luma(cs) < luma(cb) {
                return cs;
            }
            return cb;
        }
        // Lighter Color
        case 11u: {
            if luma(cs) > luma(cb) {
                return cs;
            }
            return cb;
        }
        // Hue
        case 22u: {
            return with_luma(with_spread(cs, spread(cb)), luma(cb));
        }
        // Saturation
        case 23u: {
            return with_luma(with_spread(cb, spread(cs)), luma(cb));
        }
        // Color
        case 24u: {
            return with_luma(cs, luma(cb));
        }
        // Luminosity
        case 25u: {
            return with_luma(cb, luma(cs));
        }
        default: {
            return vec3<f32>(mix_channel(cb.r, cs.r), mix_channel(cb.g, cs.g), mix_channel(cb.b, cs.b));
        }
    }
}

// A layer in MODE over the stack so far, composited as the W3C spec (and
// doc/blend.rs) does it. Written, not blended: the backdrop is in the sum.
@fragment
fn fs_stack_blend(in: VertexOutput) -> @location(0) vec4<f32> {
    let s = in.color * sample_gamma(in.tex_coord);
    let b = textureLoad(r_backdrop, vec2<i32>(in.position.xy), 0);
    let cs = unmultiplied(s);
    let cb = unmultiplied(b);
    let m = mix_rgb(cb, cs);
    let rgb = s.rgb * (1.0 - b.a) + b.rgb * (1.0 - s.a) + s.a * b.a * m;
    let a = s.a + b.a * (1.0 - s.a);
    return vec4<f32>(rgb, a);
}

// The finished stack, laid on the window as egui lays a texel: dithered, and
// for an sRGB window turned to linear. The stack texture is bound where a
// drawing's would be, and read raw — it is gamma already.
fn stack_texel(in: VertexOutput) -> vec4<f32> {
    var c = textureLoad(r_tex_color, vec2<i32>(in.position.xy), 0);
    if r_locals.dithering == 1 {
        c = vec4<f32>(dither_interleaved(c.rgb, 256.0, in.position), c.a);
    }
    return c;
}

@fragment
fn fs_blit_gamma_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    return stack_texel(in);
}

@fragment
fn fs_blit_linear_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    let c = stack_texel(in);
    return vec4<f32>(linear_from_gamma_rgb(c.rgb), c.a);
}
