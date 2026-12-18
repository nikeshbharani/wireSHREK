//! OpenGL renderer: flowing ribbons, packets and gates, with bloom. Everything
//! arrives as plain coordinates in points; layout lives in scene.rs.

use eframe::egui_glow::{self, glow};
use glow::HasContext as _;

pub const RIBBON: usize = 20; // floats per ribbon instance
pub const SPRITE: usize = 12; // floats per sprite instance
const SEG: i32 = 40;

/// A glowing gate, star or line.
#[derive(Clone, Copy, Default)]
pub struct Hub {
    pub x: f32,
    pub y: f32,
    /// Half width and half height.
    pub a: f32,
    pub b: f32,
    /// 0 for a lens, 1 for a star.
    pub round: f32,
    pub energy: f32,
    pub alpha: f32,
}

#[derive(Default)]
pub struct Picture {
    pub w: f32,
    pub h: f32,
    pub time: f32,
    pub ribbons: Vec<f32>,
    pub sprites: Vec<f32>,
    pub hubs: Vec<Hub>,
}

const RIBBON_VS: &str = r"uniform vec2 uRes;
vec4 place(vec2 p){return vec4(p.x/uRes.x*2.-1.,1.-p.y/uRes.y*2.,0,1);}
layout(location=0) in vec4 a; // p0 p1
layout(location=1) in vec4 b; // p2 p3
layout(location=2) in vec4 c; // start width, end width, up share, length
layout(location=3) in vec4 d; // rgb, alpha
layout(location=4) in vec4 e; // up phase, down phase, seed, path offset
out vec2 vUV; out float vHalf; flat out vec4 vC; flat out vec4 vE; flat out float vSplit;
void main(){
  float t=float(gl_VertexID>>1)/40.; float side=float(gl_VertexID&1)*2.-1.; float q=1.-t;
  vec2 p=q*q*q*a.xy+3.*q*q*t*a.zw+3.*q*t*t*b.xy+t*t*t*b.zw;
  vec2 g=3.*q*q*(a.zw-a.xy)+6.*q*t*(b.xy-a.zw)+3.*t*t*(b.zw-b.xy);
  vec2 n=length(g)>1e-3?normalize(vec2(-g.y,g.x)):vec2(0,1);
  float hw=mix(c.x,c.y,smoothstep(0.,1.,t))*.5; float m=hw+7.;
  vUV=vec2((e.w+t)*c.w,side*m); vHalf=hw; vC=d; vE=e; vSplit=c.z;
  gl_Position=place(p+n*side*m);
}
";

const RIBBON_FS: &str = r"uniform vec2 uRes;
float hash(vec2 p){p=fract(p*vec2(123.34,456.21));p+=dot(p,p+45.32);return fract(p.x*p.y);}
float noise(vec2 p){vec2 i=floor(p),f=fract(p);f=f*f*(3.-2.*f);
 return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),f.x),f.y);}
in vec2 vUV; in float vHalf; flat in vec4 vC; flat in vec4 vE; flat in float vSplit; out vec4 o;
void main(){
  float d=abs(vUV.y)-vHalf;
  float body=smoothstep(.8,-.8,d);
  float y=(vUV.y/max(vHalf,.5)+1.)*.5;
  float up=step(y,vSplit);
  float phase=up>.5?-vE.x:vE.y;
  vec2 q=vec2(vUV.x/90.+phase,y*min(vHalf*.35,5.)+vE.z*17.+up*9.);
  float n=noise(q)*.65+noise(q*vec2(2.3,2.1)+3.7)*.35;
  float silk=.17+1.05*pow(n,2.6);
  float seam=1.-.55*exp(-pow((y-vSplit)*vHalf*1.6,2.))*step(.02,vSplit)*step(vSplit,.98)*step(2.5,vHalf);
  float rim=smoothstep(-2.2,0.,d)*body*.35;
  float halo=exp(-max(d,0.)*.55)*.13;
  o=vec4(vC.rgb*((silk*seam+rim)*body+halo)*vC.a,1.);
}
";

const SPRITE_VS: &str = r"uniform vec2 uRes;
vec4 place(vec2 p){return vec4(p.x/uRes.x*2.-1.,1.-p.y/uRes.y*2.,0,1);}
layout(location=0) in vec4 a; // x y dirx diry
layout(location=1) in vec4 b; // length, size, kind, alpha
layout(location=2) in vec4 c; // rgb, extra
out vec2 vP; flat out vec4 vB; flat out vec4 vC;
void main(){
  vec2 k=vec2(gl_VertexID&1,gl_VertexID>>1)*2.-1.;
  vec2 h=b.z<.5?vec2(b.x+b.y*3.,b.y*3.):b.z>2.5?b.xy+1.:vec2(b.y*2.4);
  vec2 l=k*h; vP=l; vB=b; vC=c;
  vec2 x=a.zw; gl_Position=place(a.xy+x*l.x+vec2(-x.y,x.x)*l.y);
}
";

const SPRITE_FS: &str = r"uniform vec2 uRes;
in vec2 vP; flat in vec4 vB; flat in vec4 vC; out vec4 o;
void main(){
  float r=vB.y, l=length(vP); vec3 col=vC.rgb; float i=0.;
  if(vB.z<.5){ // packet: bright head, tapering tail
    float along=vP.x; float tail=clamp((along+vB.x)/max(vB.x,.01),0.,1.);
    float head=exp(-dot(vP,vP)/(r*r*.9));
    float w=r*mix(.15,.75,tail);
    float t=along<0.?tail*tail*exp(-vP.y*vP.y/(w*w))*.6:0.;
    i=head*1.5+t; col=mix(col,vec3(1),head*.75);
  }else if(vB.z<1.5){ // endpoint: glassy bead
    float d=l-r; float e=vC.a;
    float rim=exp(-d*d/(r*.22+1.)); float fill=smoothstep(1.,-1.,d);
    float glint=exp(-length(vP+r*.36)*length(vP+r*.36)/(r*r*.07));
    i=rim*(.65+e*.6)+fill*(.16+.5*e)+exp(-max(d,0.)/(r*.4))*(.12+.45*e)+glint*.3;
    col=mix(col,vec3(1),clamp(rim*.2+e*fill*.45,0.,.8));
  }else if(vB.z<2.5){ // arrival ripple
    float d=abs(l-r*(.6+vC.a*1.6)); i=exp(-d*d*.5)*(1.-vC.a);
  }else{ // rhythm bar
    vec2 q=abs(vP)-vB.xy+min(vB.x,1.5); float d=length(max(q,0.))-min(vB.x,1.5);
    i=smoothstep(.7,-.7,d);
  }
  o=vec4(col*i*vB.w,1.);
}
";

const HUB_VS: &str = r"uniform vec2 uRes;
vec4 place(vec2 p){return vec4(p.x/uRes.x*2.-1.,1.-p.y/uRes.y*2.,0,1);}
uniform vec4 uHub; uniform vec2 uPad; out vec2 vP;
void main(){vec2 k=vec2(gl_VertexID&1,gl_VertexID>>1)*2.-1.; vP=k*(uHub.zw+uPad); gl_Position=place(uHub.xy+vP);}
";

const HUB_FS: &str = r"uniform vec2 uRes;
float hash(vec2 p){p=fract(p*vec2(123.34,456.21));p+=dot(p,p+45.32);return fract(p.x*p.y);}
float noise(vec2 p){vec2 i=floor(p),f=fract(p);f=f*f*(3.-2.*f);
 return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),f.x),f.y);}
uniform vec4 uHub; uniform float uTime,uEnergy,uRound,uAlpha; in vec2 vP; out vec4 o;
void main(){
  vec2 ab=uHub.zw; float f=length(vP/ab);
  // A tapered capsule that closes into a disc when both half-sizes match.
  float taper=mix(sqrt(max(0.,1.-vP.y*vP.y/(ab.y*ab.y))),1.,uRound);
  float d=length(vec2(vP.x,max(abs(vP.y)-max(ab.y-ab.x,0.),0.)))-ab.x*taper;
  float ang=atan(vP.y,vP.x);
  float swirl=noise(vec2(vP.y/34.-uTime*.5,vP.x/7.+uTime*.25));
  float star=noise(vec2(ang*2.5+uTime*.12,f*2.-uTime*.35))*.6+noise(vec2(ang*6.-uTime*.2,f*4.))*.4;
  float tex=mix(swirl,star,uRound);
  float body=smoothstep(1.2,-1.2,d);
  float rim=exp(-d*d/5.);
  float away=max(d,0.);
  float halo=exp(-away/(9.+9.*uRound+8.*uEnergy))*(.16+.2*uEnergy);
  float rays=uRound*exp(-away/60.)*pow(noise(vec2(ang*7.,uTime*.18)),3.)*.5;
  vec3 c=vec3(.42,1.,.80);
  vec3 col=c*(halo+rays*(.4+uEnergy))+mix(c,vec3(1),.45)*(body*(.14+.75*tex*tex+.3*uEnergy)+rim*.75);
  float fade=smoothstep(1.,.75,max(abs(vP.x)/(ab.x+60.),abs(vP.y)/(ab.y+60.)));
  o=vec4(col*uAlpha*fade,1.);
}
";

const QUAD_VS: &str = r"out vec2 uv; void main(){uv=vec2(gl_VertexID&1,gl_VertexID>>1)*2.; gl_Position=vec4(uv*2.-1.,0,1);}
";

const BLUR_FS: &str = r"uniform sampler2D uT; uniform vec2 uD; in vec2 uv; out vec4 o;
void main(){
  vec3 c=texture(uT,uv).rgb*.227;
  c+=(texture(uT,uv+uD*1.385).rgb+texture(uT,uv-uD*1.385).rgb)*.316;
  c+=(texture(uT,uv+uD*3.231).rgb+texture(uT,uv-uD*3.231).rgb)*.0703;
  o=vec4(c,1);
}
";

const FINAL_FS: &str = r"uniform vec2 uRes;
float hash(vec2 p){p=fract(p*vec2(123.34,456.21));p+=dot(p,p+45.32);return fract(p.x*p.y);}
float noise(vec2 p){vec2 i=floor(p),f=fract(p);f=f*f*(3.-2.*f);
 return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),f.x),f.y);}
uniform sampler2D uT,uB1,uB2; uniform float uBloom; in vec2 uv; out vec4 o;
void main(){
  vec2 p=(uv-.5)*vec2(uRes.x/uRes.y,1.);
  vec3 bg=mix(vec3(.034,.078,.066),vec3(.014,.030,.028),smoothstep(.05,.95,length(p)));
  vec3 c=texture(uT,uv).rgb+(texture(uB1,uv).rgb*.65+texture(uB2,uv).rgb*.8)*uBloom;
  c=1.-exp(-c*1.25);
  o=vec4(bg+c*(1.-bg)+(hash(gl_FragCoord.xy)-.5)/200.,1);
}
";

struct Program {
    p: glow::Program,
}

struct Target {
    tex: glow::Texture,
    fb: glow::Framebuffer,
    w: i32,
    h: i32,
}

struct Batch {
    vao: glow::VertexArray,
    buf: glow::Buffer,
    stride: usize,
}

pub struct Renderer {
    ribbon: Program,
    sprite: Program,
    hub: Program,
    blur: Program,
    last: Program,
    ribbons: Batch,
    sprites: Batch,
    empty: glow::VertexArray,
    targets: Vec<Target>,
    es: bool,
    /// Resolution scale, lowered when frames run long.
    pub quality: f32,
    ceiling: f32,
    slow: f32,
    fast: u32,
}

impl Renderer {
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let es = gl.version().is_embedded;
            if es {
                let e = gl.supported_extensions();
                if !e.contains("GL_EXT_color_buffer_float") && !e.contains("GL_EXT_color_buffer_half_float") {
                    return Err("The graphics driver is missing a feature (float targets).".into());
                }
            }
            let prog = |vs: &str, fs: &str| -> Result<Program, String> {
                let head = if es { "#version 300 es\nprecision highp float;\nprecision highp int;\n" } else { "#version 330 core\n" };
                let p = gl.create_program()?;
                for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
                    let s = gl.create_shader(kind)?;
                    gl.shader_source(s, &format!("{head}{src}"));
                    gl.compile_shader(s);
                    if !gl.get_shader_compile_status(s) {
                        return Err(gl.get_shader_info_log(s));
                    }
                    gl.attach_shader(p, s);
                    gl.delete_shader(s);
                }
                gl.link_program(p);
                if !gl.get_program_link_status(p) {
                    return Err(gl.get_program_info_log(p));
                }
                Ok(Program { p })
            };
            let batch = |floats: usize| -> Result<Batch, String> {
                let (vao, buf) = (gl.create_vertex_array()?, gl.create_buffer()?);
                gl.bind_vertex_array(Some(vao));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(buf));
                for i in 0..floats as u32 / 4 {
                    gl.enable_vertex_attrib_array(i);
                    gl.vertex_attrib_pointer_f32(i, 4, glow::FLOAT, false, floats as i32 * 4, i as i32 * 16);
                    gl.vertex_attrib_divisor(i, 1);
                }
                gl.bind_vertex_array(None);
                Ok(Batch { vao, buf, stride: floats })
            };
            Ok(Renderer {
                ribbon: prog(RIBBON_VS, RIBBON_FS)?,
                sprite: prog(SPRITE_VS, SPRITE_FS)?,
                hub: prog(HUB_VS, HUB_FS)?,
                blur: prog(QUAD_VS, BLUR_FS)?,
                last: prog(QUAD_VS, FINAL_FS)?,
                ribbons: batch(RIBBON)?,
                sprites: batch(SPRITE)?,
                empty: gl.create_vertex_array()?,
                targets: vec![],
                es,
                quality: 1.0,
                ceiling: 1.0,
                slow: 0.0,
                fast: 0,
            })
        }
    }

    /// Trade resolution for smoothness when frames run long, and back.
    pub fn adapt(&mut self, frame_ms: f32) {
        if frame_ms > 200.0 {
            return; // a stall or a hidden window, not a trend
        }
        self.slow = if frame_ms > 25.0 { self.slow + 1.0 } else { (self.slow - 0.5).max(0.0) };
        self.fast = if frame_ms < 18.0 { self.fast + 1 } else { 0 };
        if self.slow > 25.0 && self.quality > 0.35 {
            self.quality *= 0.8;
            self.ceiling = self.quality;
            self.slow = 0.0;
        } else if self.fast > 900 && self.quality < (self.ceiling * 1.25).min(1.0) {
            self.quality = (self.quality * 1.25).min(1.0);
            self.fast = 0;
        }
    }

    unsafe fn resize(&mut self, gl: &glow::Context, w: i32, h: i32) {
        if self.targets.first().is_some_and(|t| (t.w, t.h) == (w, h)) {
            return;
        }
        for t in self.targets.drain(..) {
            gl.delete_texture(t.tex);
            gl.delete_framebuffer(t.fb);
        }
        for d in [1, 4, 4, 12, 12] {
            let (w, h) = ((w / d).max(1), (h / d).max(1));
            let (Ok(tex), Ok(fb)) = (gl.create_texture(), gl.create_framebuffer()) else { return };
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_image_2d(
                glow::TEXTURE_2D, 0, glow::RGBA16F as i32, w, h, 0, glow::RGBA, glow::HALF_FLOAT,
                glow::PixelUnpackData::Slice(None),
            );
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fb));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
            self.targets.push(Target { tex, fb, w, h });
        }
    }

    /// Draw into the rectangle egui gave us.
    pub fn draw(&mut self, painter: &egui_glow::Painter, info: &eframe::egui::PaintCallbackInfo, pic: &Picture) {
        let gl: &glow::Context = painter.gl();
        let vp = info.viewport_in_pixels();
        let (w, h) = ((vp.width_px as f32 * self.quality) as i32, (vp.height_px as f32 * self.quality) as i32);
        if w < 4 || h < 4 {
            return;
        }
        unsafe {
            while gl.get_error() != glow::NO_ERROR {}
            self.resize(gl, w, h);
            if self.targets.len() != 5 {
                return;
            }
            let set2 = |p: &Program, n: &str, x: f32, y: f32| gl.uniform_2_f32(gl.get_uniform_location(p.p, n).as_ref(), x, y);
            let set1 = |p: &Program, n: &str, x: f32| gl.uniform_1_f32(gl.get_uniform_location(p.p, n).as_ref(), x);

            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::DEPTH_TEST);
            if !self.es {
                gl.disable(glow::FRAMEBUFFER_SRGB);
            }
            gl.active_texture(glow::TEXTURE0);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.targets[0].fb));
            gl.viewport(0, 0, w, h);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::ONE, glow::ONE);

            let batch = |p: &Program, b: &Batch, data: &[f32], verts: i32| {
                if data.is_empty() {
                    return;
                }
                gl.use_program(Some(p.p));
                set2(p, "uRes", pic.w, pic.h);
                gl.bind_vertex_array(Some(b.vao));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(b.buf));
                let raw = std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), std::mem::size_of_val(data));
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, raw, glow::DYNAMIC_DRAW);
                gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, verts, (data.len() / b.stride) as i32);
            };
            batch(&self.ribbon, &self.ribbons, &pic.ribbons, (SEG + 1) * 2);

            gl.bind_vertex_array(Some(self.empty));
            gl.use_program(Some(self.hub.p));
            set2(&self.hub, "uRes", pic.w, pic.h);
            set2(&self.hub, "uPad", 60.0, 60.0);
            set1(&self.hub, "uTime", pic.time);
            for h in pic.hubs.iter().filter(|h| h.alpha > 0.01) {
                gl.uniform_4_f32(gl.get_uniform_location(self.hub.p, "uHub").as_ref(), h.x, h.y, h.a, h.b);
                set1(&self.hub, "uEnergy", h.energy);
                set1(&self.hub, "uRound", h.round);
                set1(&self.hub, "uAlpha", h.alpha);
                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            }
            batch(&self.sprite, &self.sprites, &pic.sprites, 4);
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(Some(self.empty));

            gl.use_program(Some(self.blur.p));
            for (from, to, across) in [(0, 1, true), (1, 2, false), (2, 3, true), (3, 4, false)] {
                let t = &self.targets[to];
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fb));
                gl.viewport(0, 0, t.w, t.h);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.targets[from].tex));
                let (x, y) = if across { (1.0 / t.w as f32, 0.0) } else { (0.0, 1.0 / t.h as f32) };
                set2(&self.blur, "uD", x, y);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }

            gl.bind_framebuffer(glow::FRAMEBUFFER, painter.intermediate_fbo());
            gl.viewport(vp.left_px, vp.from_bottom_px, vp.width_px, vp.height_px);
            let clip = info.clip_rect_in_pixels();
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(clip.left_px, clip.from_bottom_px, clip.width_px, clip.height_px);
            gl.use_program(Some(self.last.p));
            set2(&self.last, "uRes", pic.w, pic.h);
            set1(&self.last, "uBloom", 0.9);
            for (i, (n, t)) in [("uT", 0), ("uB1", 2), ("uB2", 4)].into_iter().enumerate() {
                gl.active_texture(glow::TEXTURE0 + i as u32);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.targets[t].tex));
                gl.uniform_1_i32(gl.get_uniform_location(self.last.p, n).as_ref(), i as i32);
            }
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            // Leave no scene texture bound where the next frame renders into it.
            for i in (0..3).rev() {
                gl.active_texture(glow::TEXTURE0 + i);
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
            gl.bind_vertex_array(None);
        }
    }
}
