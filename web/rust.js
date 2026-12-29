<script>
// walk / swim / fly now run in Rust; clouds, waves, reflection and FPS are the original renderer
(async()=>{
const X=(await WebAssembly.instantiate(Uint8Array.from(atob(document.getElementById('wasm').textContent),c=>c.charCodeAt(0)),{})).instance.exports;
while(!heights||!shore)await new Promise(r=>setTimeout(r,200));
const h=X.alloc(heights.byteLength);new Float32Array(X.memory.buffer,h,heights.length).set(heights);
const s=X.alloc(shore.length);new Uint8Array(X.memory.buffer,s,shore.length).set(shore);
const buf=X.alloc(15*8);X.init(h,s);
walk=dt=>{
  const jumped=keys.Space||vy>0;vy=0;
  new Float64Array(X.memory.buffer,buf,15).set([dt,move.x*flipX+(keys.KeyD||0)-(keys.KeyA||0),move.y+(keys.KeyW||0)-(keys.KeyS||0),
    lift+(keys.KeyE||keys.Space?1:0)-(keys.KeyQ||0),+jumped,+!!(keys.ShiftLeft||$('run').classList.contains('on')),
    S.yaw,S.pitch,S.px,S.pz,S.h,+flying_,flyMul,waveT,rough]);
  X.step(buf);
  const o=new Float64Array(X.memory.buffer,buf,7),was=[flying_,swimming].join();
  [S.px,S.pz,S.h,S.alt]=o;flying_=!!o[4];swimming=!!o[5];dive=o[6];
  if([flying_,swimming].join()!==was)buttons();
};
})();
</script>
