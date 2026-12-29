//! Loaders for the model formats accepted by the WGPU renderer.
//! The loaders are deliberately GPU-agnostic: they turn an asset into the
//! engine's interleaved `Vertex` format and can therefore be used by FFI too.

use crate::vertex::Vertex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFormat { Obj, Md3, Iqm }

#[derive(Debug, Clone)]
pub struct LoadedModel { pub vertices: Vec<Vertex>, pub indices: Vec<u32>, pub frames: Vec<Vec<Vertex>>, pub format: ModelFormat }

/// CPU-side MD3 frame clock. The C++ bridge can keep one instance per actor
/// and upload `sample()` to its vertex buffer before issuing `uzrs_draw3d`.
#[derive(Debug, Clone)]
pub struct Md3Animator { pub model: LoadedModel, pub time: f32, pub fps: f32, pub looping: bool }
impl Md3Animator {
    pub fn new(model: LoadedModel, fps: f32) -> Result<Self, ModelError> {
        if model.format != ModelFormat::Md3 || model.frames.is_empty() { return Err(ModelError::Invalid("MD3 animation requires frames")); }
        Ok(Self { model, time: 0.0, fps: fps.max(0.001), looping: true })
    }
    pub fn advance(&mut self, seconds: f32) { self.time = (self.time + seconds.max(0.0)).max(0.0); }
    pub fn frame(&self) -> usize { let n=self.model.frames.len(); if self.looping { ((self.time*self.fps) as usize)%n } else { ((self.time*self.fps) as usize).min(n-1) } }
    pub fn sample(&self) -> Vec<Vertex> {
        let n=self.model.frames.len(); let a=self.frame(); let next=if a+1<n {a+1} else if self.looping {0}else{a};
        let alpha=(self.time*self.fps).fract(); self.model.frames[a].iter().zip(&self.model.frames[next]).map(|(x,y)| Vertex { position: lerp3(x.position,y.position,alpha), color:x.color, uv:x.uv, normal:normalize3(lerp3(x.normal,y.normal,alpha)) }).collect()
    }
}
/// Converte vértices para o layout de FModelVertex (44 bytes), que é o que o
/// pipeline de modelo espera: posição (0), uv (12), packedNormal (20),
/// lu/lv/lindex (24..36) e bone bytes (36..44). Segue FModelVertex::Set e SetNormal.
pub fn model_vertex_bytes(vertices: &[Vertex]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vertices.len() * 44);
    append_model_vertex_bytes(&mut out, vertices);
    out
}

/// Appends the GPU representation to a caller-owned buffer so batches of model
/// frames can be packed without allocating a temporary `Vec` for every frame.
pub fn append_model_vertex_bytes(out: &mut Vec<u8>, vertices: &[Vertex]) {
    out.reserve(vertices.len().saturating_mul(44));
    for v in vertices {
        let inx = ((v.normal[0] * 512.0) as i32).clamp(-512, 511);
        let iny = ((v.normal[1] * 512.0) as i32).clamp(-512, 511);
        let inz = ((v.normal[2] * 512.0) as i32).clamp(-512, 511);
        let packed: u32 = ((inz & 1023) as u32) << 20 | ((iny & 1023) as u32) << 10 | ((inx & 1023) as u32);
        out.extend_from_slice(bytemuck::bytes_of(&v.position));
        out.extend_from_slice(bytemuck::bytes_of(&v.uv));
        out.extend_from_slice(&packed.to_ne_bytes());
        out.extend_from_slice(&0.0f32.to_ne_bytes());
        out.extend_from_slice(&0.0f32.to_ne_bytes());
        out.extend_from_slice(&(-1.0f32).to_ne_bytes());
        out.extend_from_slice(&[0u8; 8]);
    }
}

fn lerp3(a:[f32;3],b:[f32;3],t:f32)->[f32;3]{[a[0]+(b[0]-a[0])*t,a[1]+(b[1]-a[1])*t,a[2]+(b[2]-a[2])*t]}
fn normalize3(v:[f32;3])->[f32;3]{let l=(v[0]*v[0]+v[1]*v[1]+v[2]*v[2]).sqrt();if l>0.00001{[v[0]/l,v[1]/l,v[2]/l]}else{[0.0,0.0,1.0]}}

#[derive(Debug)]
pub enum ModelError { UnsupportedExtension, Invalid(&'static str), Malformed(String) }

pub fn load_model(path: &str, data: &[u8]) -> Result<LoadedModel, ModelError> {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "obj" => parse_obj(std::str::from_utf8(data).map_err(|_| ModelError::Invalid("OBJ is not UTF-8"))?),
        "md3" => parse_md3(data),
        "iqm" => parse_iqm(data),
        _ => Err(ModelError::UnsupportedExtension),
    }
}

fn parse_obj(src: &str) -> Result<LoadedModel, ModelError> {
    let mut p = Vec::<[f32;3]>::new(); let mut t = Vec::<[f32;2]>::new(); let mut n = Vec::<[f32;3]>::new();
    let mut vertices = Vec::new(); let mut indices = Vec::new();
    for line in src.lines() {
        let mut s = line.split_whitespace(); let Some(tag) = s.next() else { continue };
        match tag { "v" => p.push([f(s.next())?, f(s.next())?, f(s.next())?]),
            "vt" => t.push([f(s.next())?, 1.0-f(s.next())?]),
            "vn" => n.push([f(s.next())?, f(s.next())?, f(s.next())?]),
            "f" => { let refs: Vec<_> = s.map(parse_ref).collect::<Result<_,_>>()?; if refs.len()<3 { continue }
                for k in 1..refs.len()-1 { for &r in [&refs[0], &refs[k], &refs[k+1]] { let pos=p.get(idx(r.0,p.len())?).ok_or(ModelError::Invalid("OBJ position"))?; let uv=match r.1 {Some(i)=>*t.get(idx(i,t.len())?).ok_or(ModelError::Invalid("OBJ UV"))?,None=>[0.0,0.0]}; let normal=match r.2 {Some(i)=>*n.get(idx(i,n.len())?).ok_or(ModelError::Invalid("OBJ normal"))?,None=>[0.0,0.0,1.0]}; indices.push(vertices.len() as u32); vertices.push(Vertex{position:*pos,color:[1.0;3],uv,normal}); } } }, _ => {} }
    }
    Ok(LoadedModel{vertices:vertices.clone(),indices,frames:vec![vertices],format:ModelFormat::Obj})
}
fn f(v: Option<&str>) -> Result<f32,ModelError> { v.ok_or(ModelError::Invalid("OBJ number"))?.parse().map_err(|_|ModelError::Invalid("OBJ number")) }
fn parse_ref(v:&str)->Result<(isize,Option<isize>,Option<isize>),ModelError>{let a:Vec<_>=v.split('/').collect(); Ok((a[0].parse().map_err(|_|ModelError::Invalid("OBJ index"))?,if a.len()>1&&!a[1].is_empty(){Some(a[1].parse().map_err(|_|ModelError::Invalid("OBJ index"))?)}else{None},if a.len()>2&&!a[2].is_empty(){Some(a[2].parse().map_err(|_|ModelError::Invalid("OBJ index"))?)}else{None}))}
fn idx(i:isize,len:usize)->Result<usize,ModelError>{let x=if i<0 {len as isize+i}else{i-1}; if x<0||x as usize>=len{Err(ModelError::Invalid("OBJ index"))}else{Ok(x as usize)}}

fn u32le(d:&[u8],o:usize)->Result<usize,ModelError>{if o+4>d.len(){return Err(ModelError::Invalid("truncated MD3"))}Ok(u32::from_le_bytes(d[o..o+4].try_into().unwrap()) as usize)}
fn i16le(d:&[u8],o:usize)->Result<i16,ModelError>{if o+2>d.len(){return Err(ModelError::Invalid("truncated MD3"))}Ok(i16::from_le_bytes(d[o..o+2].try_into().unwrap()))}
fn f32le(d:&[u8],o:usize)->Result<f32,ModelError>{if o+4>d.len(){return Err(ModelError::Invalid("truncated MD3"))}Ok(f32::from_le_bytes(d[o..o+4].try_into().unwrap()))}

fn parse_md3(data:&[u8])->Result<LoadedModel,ModelError>{
 if data.len()<108||&data[0..4]!=b"IDP3"||i32::from_le_bytes(data[4..8].try_into().unwrap())!=15{return Err(ModelError::Invalid("invalid MD3 header"))}
 let nf=u32le(data,76)?; let ns=u32le(data,84)?; let so=u32le(data,100)?;
 if nf==0||ns==0||so>=data.len(){return Err(ModelError::Invalid("empty MD3"))}
 let mut frames=vec![Vec::new();nf]; let mut indices=Vec::new(); let mut pos=so;
 for _ in 0..ns { if pos+108>data.len()||&data[pos..pos+4]!=b"IDP3"{return Err(ModelError::Invalid("invalid MD3 surface"))}
  let snf=u32le(data,pos+72)?; let nv=u32le(data,pos+80)?; let nt=u32le(data,pos+84)?; let ot=u32le(data,pos+88)?; let ost=u32le(data,pos+96)?; let ox=u32le(data,pos+100)?; let oe=u32le(data,pos+104)?;
  if snf!=nf||pos+oe>data.len(){return Err(ModelError::Invalid("invalid MD3 surface offsets"))}
  let base=frames[0].len() as u32; for i in 0..nt {for j in 0..3 {indices.push(base+u32le(data,pos+ot+i*12+j*4)? as u32);}}
  for fi in 0..nf { let mut verts=Vec::with_capacity(nv); for vi in 0..nv {let st=pos+ost+vi*8; let uv=[f32le(data,st)?,1.0-f32le(data,st+4)?]; let xo=pos+ox+(fi*nv+vi)*8; let xyz=[i16le(data,xo)? as f32/64.0,i16le(data,xo+2)? as f32/64.0,i16le(data,xo+4)? as f32/64.0]; let lat=data[xo+6] as f32*(std::f32::consts::TAU/256.0); let lng=data[xo+7] as f32*(std::f32::consts::TAU/256.0); let normal=[lat.cos()*lng.sin(),lat.sin()*lng.sin(),lng.cos()]; verts.push(Vertex{position:xyz,color:[1.0;3],uv,normal});} frames[fi].extend(verts); }
  pos+=oe;
 }
 Ok(LoadedModel{vertices:frames[0].clone(),indices,frames,format:ModelFormat::Md3})
}
fn parse_iqm(data:&[u8])->Result<LoadedModel,ModelError>{if data.len()<124||&data[0..16]!=b"INTERQUAKEMODEL\0"{return Err(ModelError::Invalid("invalid IQM header"))} Err(ModelError::Malformed("IQM geometry loader not yet implemented".into()))}

#[cfg(test)] mod tests { use super::*;
 #[test] fn obj_triangle(){let m=load_model("tri.obj",b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();assert_eq!(m.vertices.len(),3);assert_eq!(m.indices.len(),3);}
 #[test] fn format_headers(){assert!(matches!(load_model("x.md3",b"IDP3"),Err(ModelError::Invalid(_))));assert!(matches!(load_model("x.iqm",b"INTERQUAKEMODEL\0"),Err(ModelError::Invalid(_))));}
}
