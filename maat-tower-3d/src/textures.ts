import * as THREE from 'three';

export interface ProceduralTextureSet {
  maatCeramic: THREE.CanvasTexture;
  maatCeramicBump: THREE.CanvasTexture;
  travertine: THREE.CanvasTexture;
  travertineBump: THREE.CanvasTexture;
  ribbedConcrete: THREE.CanvasTexture;
  ribbedConcreteBump: THREE.CanvasTexture;
  obsidianTile: THREE.CanvasTexture;
  warmWood: THREE.CanvasTexture;
  brushedBrass: THREE.CanvasTexture;
  terrazzoLight: THREE.CanvasTexture;
  terrazzoDark: THREE.CanvasTexture;
  waterBump: THREE.CanvasTexture;
  starMap: THREE.CanvasTexture;
}

function makeCanvas(w: number, h: number): [HTMLCanvasElement, CanvasRenderingContext2D] {
  const canvas = document.createElement('canvas');
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext('2d')!;
  return [canvas, ctx];
}

function configureTexture(canvas: HTMLCanvasElement, repeatX = 1, repeatY = 1, isColor = true): THREE.CanvasTexture {
  const tex = new THREE.CanvasTexture(canvas);
  tex.wrapS = THREE.RepeatWrapping;
  tex.wrapT = THREE.RepeatWrapping;
  tex.repeat.set(repeatX, repeatY);
  tex.anisotropy = 8;
  if (isColor) {
    tex.colorSpace = THREE.SRGBColorSpace;
  }
  tex.needsUpdate = true;
  return tex;
}

/**
 * Cerâmica branca tridimensional ondulada inspirada na fachada do MAAT (Lisboa)
 */
function createMaatCeramicTextures(): { color: THREE.CanvasTexture; bump: THREE.CanvasTexture } {
  const [c, ctx] = makeCanvas(512, 512);
  const [bc, bctx] = makeCanvas(512, 512);

  ctx.fillStyle = '#eceae3';
  ctx.fillRect(0, 0, 512, 512);
  bctx.fillStyle = '#606060';
  bctx.fillRect(0, 0, 512, 512);

  const cols = 8;
  const rows = 16;
  const cellW = 512 / cols;
  const cellH = 512 / rows;

  for (let r = 0; r < rows; r++) {
    const offset = (r % 2) * (cellW * 0.5);
    for (let col = -1; col <= cols; col++) {
      const x = col * cellW + offset;
      const y = r * cellH;
      const wave = Math.sin((col / cols) * Math.PI * 2 + r * 0.45) * 0.5 + 0.5;

      // Azulejo trapezoidal chanfrado
      const grad = ctx.createLinearGradient(x, y, x, y + cellH);
      const topLum = Math.round(234 + wave * 18);
      const botLum = Math.round(196 + wave * 20);
      grad.addColorStop(0, `rgb(${topLum}, ${topLum - 2}, ${topLum - 6})`);
      grad.addColorStop(0.55, `rgb(${topLum - 8}, ${topLum - 10}, ${topLum - 14})`);
      grad.addColorStop(1, `rgb(${botLum}, ${botLum - 3}, ${botLum - 8})`);

      ctx.fillStyle = grad;
      ctx.fillRect(x + 1.5, y + 1.5, cellW - 3, cellH - 3);

      // Relevo no bump map
      const bGrad = bctx.createLinearGradient(x, y, x, y + cellH);
      const peak = Math.round(170 + wave * 80);
      bGrad.addColorStop(0, `rgb(${peak},${peak},${peak})`);
      bGrad.addColorStop(0.45, 'rgb(245,245,245)');
      bGrad.addColorStop(1, 'rgb(70,70,70)');
      bctx.fillStyle = bGrad;
      bctx.fillRect(x + 2, y + 2, cellW - 4, cellH - 4);
    }
  }

  return {
    color: configureTexture(c, 3, 2, true),
    bump: configureTexture(bc, 3, 2, false),
  };
}

/**
 * Travertino arenítico arquitetônico com veios horizontais e juntas de cantaria
 */
function createTravertineTextures(): { color: THREE.CanvasTexture; bump: THREE.CanvasTexture } {
  const [c, ctx] = makeCanvas(512, 512);
  const [bc, bctx] = makeCanvas(512, 512);

  ctx.fillStyle = '#d7c6ab';
  ctx.fillRect(0, 0, 512, 512);
  bctx.fillStyle = '#909090';
  bctx.fillRect(0, 0, 512, 512);

  // Veios geológicos sutis
  for (let i = 0; i < 180; i++) {
    const y = (i * 2.9) % 512;
    const alpha = 0.04 + (i % 5) * 0.015;
    ctx.fillStyle = i % 2 === 0 ? `rgba(145, 118, 86, ${alpha})` : `rgba(248, 238, 220, ${alpha})`;
    ctx.fillRect(0, y, 512, 1.5 + (i % 4));
  }

  // Blocos de cantaria
  const rows = 8;
  const rowH = 512 / rows;
  ctx.strokeStyle = 'rgba(92, 74, 52, 0.34)';
  ctx.lineWidth = 2;
  bctx.strokeStyle = '#303030';
  bctx.lineWidth = 3;

  for (let r = 0; r < rows; r++) {
    const y = r * rowH;
    ctx.beginPath();
    ctx.moveTo(0, y);
    ctx.lineTo(512, y);
    ctx.stroke();

    bctx.beginPath();
    bctx.moveTo(0, y);
    bctx.lineTo(512, y);
    bctx.stroke();

    const offset = (r % 2) * 128;
    for (let x = offset; x < 512; x += 256) {
      ctx.beginPath();
      ctx.moveTo(x, y);
      ctx.lineTo(x, y + rowH);
      ctx.stroke();

      bctx.beginPath();
      bctx.moveTo(x, y);
      bctx.lineTo(x, y + rowH);
      bctx.stroke();
    }
  }

  return {
    color: configureTexture(c, 2, 2, true),
    bump: configureTexture(bc, 2, 2, false),
  };
}

/**
 * Concreto arquitetônico canelado (neo-brutalismo quente)
 */
function createRibbedConcreteTextures(): { color: THREE.CanvasTexture; bump: THREE.CanvasTexture } {
  const [c, ctx] = makeCanvas(512, 512);
  const [bc, bctx] = makeCanvas(512, 512);

  const ribs = 32;
  const ribW = 512 / ribs;

  for (let i = 0; i < ribs; i++) {
    const x = i * ribW;
    const grad = ctx.createLinearGradient(x, 0, x + ribW, 0);
    grad.addColorStop(0, '#6e6a64');
    grad.addColorStop(0.25, '#8c877f');
    grad.addColorStop(0.65, '#817c74');
    grad.addColorStop(1, '#5d5954');
    ctx.fillStyle = grad;
    ctx.fillRect(x, 0, ribW, 512);

    const bGrad = bctx.createLinearGradient(x, 0, x + ribW, 0);
    bGrad.addColorStop(0, '#383838');
    bGrad.addColorStop(0.3, '#dcdcdc');
    bGrad.addColorStop(0.7, '#bebebe');
    bGrad.addColorStop(1, '#2a2a2a');
    bctx.fillStyle = bGrad;
    bctx.fillRect(x, 0, ribW, 512);
  }

  // Linhas sutis de fôrma horizontal
  ctx.fillStyle = 'rgba(40,38,34,0.22)';
  for (let y = 128; y < 512; y += 128) {
    ctx.fillRect(0, y, 512, 2);
  }

  return {
    color: configureTexture(c, 3, 2, true),
    bump: configureTexture(bc, 3, 2, false),
  };
}

function createTerrazzoTexture(base: string, dark: string, brassLine: string): THREE.CanvasTexture {
  const [c, ctx] = makeCanvas(512, 512);
  ctx.fillStyle = base;
  ctx.fillRect(0, 0, 512, 512);

  // Grânulos sutis de pedra
  let seed = 42;
  const rand = () => {
    seed = (seed * 1664525 + 1013904223) % 4294967296;
    return seed / 4294967296;
  };
  for (let i = 0; i < 650; i++) {
    const x = rand() * 512;
    const y = rand() * 512;
    const s = 1.5 + rand() * 4.5;
    ctx.fillStyle = rand() > 0.5 ? dark : 'rgba(255,244,224,0.28)';
    ctx.fillRect(x, y, s, s * 0.8);
  }

  // Frisos de latão embutidos em grade arquitetônica
  ctx.strokeStyle = brassLine;
  ctx.lineWidth = 3;
  for (let g = 0; g <= 512; g += 128) {
    ctx.beginPath();
    ctx.moveTo(g, 0);
    ctx.lineTo(g, 512);
    ctx.stroke();

    ctx.beginPath();
    ctx.moveTo(0, g);
    ctx.lineTo(512, g);
    ctx.stroke();
  }

  return configureTexture(c, 4, 4, true);
}

function createObsidianTileTexture(): THREE.CanvasTexture {
  const [c, ctx] = makeCanvas(512, 512);
  ctx.fillStyle = '#1b1d23';
  ctx.fillRect(0, 0, 512, 512);

  for (let r = 0; r < 4; r++) {
    for (let col = 0; col < 4; col++) {
      const shade = 24 + ((r + col) % 2) * 6;
      ctx.fillStyle = `rgb(${shade}, ${shade + 2}, ${shade + 7})`;
      ctx.fillRect(col * 128 + 3, r * 128 + 3, 122, 122);
    }
  }
  ctx.strokeStyle = 'rgba(214, 168, 78, 0.38)';
  ctx.lineWidth = 2;
  for (let i = 0; i <= 512; i += 128) {
    ctx.beginPath();
    ctx.moveTo(i, 0);
    ctx.lineTo(i, 512);
    ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(0, i);
    ctx.lineTo(512, i);
    ctx.stroke();
  }
  return configureTexture(c, 4, 4, true);
}

function createWarmWoodTexture(): THREE.CanvasTexture {
  const [c, ctx] = makeCanvas(512, 512);
  ctx.fillStyle = '#6c472c';
  ctx.fillRect(0, 0, 512, 512);
  const slats = 16;
  const w = 512 / slats;
  for (let i = 0; i < slats; i++) {
    const x = i * w;
    const tone = 92 + ((i * 17) % 26);
    ctx.fillStyle = `rgb(${tone + 20}, ${Math.round(tone * 0.72)}, ${Math.round(tone * 0.44)})`;
    ctx.fillRect(x + 2, 0, w - 4, 512);
    ctx.fillStyle = 'rgba(30,15,5,0.45)';
    ctx.fillRect(x, 0, 2, 512);
  }
  return configureTexture(c, 3, 2, true);
}

function createBrushedBrassTexture(): THREE.CanvasTexture {
  const [c, ctx] = makeCanvas(256, 256);
  const grad = ctx.createLinearGradient(0, 0, 256, 256);
  grad.addColorStop(0, '#c89b42');
  grad.addColorStop(0.5, '#e6c26e');
  grad.addColorStop(1, '#a97b2c');
  ctx.fillStyle = grad;
  ctx.fillRect(0, 0, 256, 256);
  for (let y = 0; y < 256; y += 2) {
    ctx.fillStyle = y % 4 === 0 ? 'rgba(255,255,255,0.08)' : 'rgba(60,40,10,0.07)';
    ctx.fillRect(0, y, 256, 1);
  }
  return configureTexture(c, 1, 1, true);
}

function createWaterBumpTexture(): THREE.CanvasTexture {
  const [c, ctx] = makeCanvas(256, 256);
  ctx.fillStyle = '#808080';
  ctx.fillRect(0, 0, 256, 256);
  for (let y = 0; y < 256; y++) {
    for (let x = 0; x < 256; x += 2) {
      const v =
        Math.sin(x * 0.098 + Math.cos(y * 0.073) * 2.2) * 0.5 +
        Math.cos(y * 0.123 - x * 0.049) * 0.5;
      const g = Math.round(128 + v * 58);
      ctx.fillStyle = `rgb(${g},${g},${g})`;
      ctx.fillRect(x, y, 2, 1);
    }
  }
  return configureTexture(c, 6, 6, false);
}

function createStarMapTexture(): THREE.CanvasTexture {
  const [c, ctx] = makeCanvas(512, 512);
  ctx.fillStyle = '#0f1628';
  ctx.fillRect(0, 0, 512, 512);

  // Anéis celestes dourados
  ctx.strokeStyle = 'rgba(218, 174, 88, 0.52)';
  ctx.lineWidth = 2;
  for (const r of [60, 115, 170, 225]) {
    ctx.beginPath();
    ctx.arc(256, 256, r, 0, Math.PI * 2);
    ctx.stroke();
  }
  // Meridianos
  for (let a = 0; a < 12; a++) {
    const rad = (a * Math.PI) / 6;
    ctx.beginPath();
    ctx.moveTo(256, 256);
    ctx.lineTo(256 + Math.cos(rad) * 240, 256 + Math.sin(rad) * 240);
    ctx.stroke();
  }
  // Estrelas
  let s = 1337;
  const rnd = () => {
    s = (s * 1103515245 + 12345) % 2147483648;
    return s / 2147483648;
  };
  for (let i = 0; i < 160; i++) {
    const x = rnd() * 512;
    const y = rnd() * 512;
    const sz = 1 + rnd() * 2.3;
    ctx.fillStyle = rnd() > 0.7 ? '#ffd68a' : '#dbe8ff';
    ctx.beginPath();
    ctx.arc(x, y, sz, 0, Math.PI * 2);
    ctx.fill();
  }
  return configureTexture(c, 1, 1, true);
}

export function createFloorSignTexture(code: string, name: string, accentHex: string): THREE.CanvasTexture {
  const [c, ctx] = makeCanvas(512, 160);
  ctx.fillStyle = '#151821';
  ctx.fillRect(0, 0, 512, 160);

  ctx.strokeStyle = accentHex;
  ctx.lineWidth = 5;
  ctx.strokeRect(8, 8, 496, 144);

  // Número do andar em destaque
  ctx.fillStyle = accentHex;
  ctx.font = '700 66px Georgia, serif';
  ctx.textBaseline = 'middle';
  ctx.fillText(code, 28, 82);

  // Linha divisória vertical
  ctx.fillStyle = 'rgba(255,255,255,0.22)';
  ctx.fillRect(128, 30, 2, 100);

  // Título e subtítulo
  ctx.fillStyle = '#f5f1e8';
  ctx.font = '600 28px "Segoe UI", sans-serif';
  ctx.fillText(name.toUpperCase(), 148, 66);

  ctx.fillStyle = 'rgba(218, 198, 162, 0.85)';
  ctx.font = '500 17px "Segoe UI", sans-serif';
  ctx.fillText('EDIFÍCIO MAAT  •  PAVIMENTO ' + code, 148, 106);

  const tex = new THREE.CanvasTexture(c);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.anisotropy = 4;
  return tex;
}

export function createWeightBadgeTexture(label: string, accent = '#e8c166'): THREE.CanvasTexture {
  const [c, ctx] = makeCanvas(256, 128);
  ctx.fillStyle = 'rgba(16, 18, 26, 0.92)';
  ctx.fillRect(0, 0, 256, 128);
  ctx.strokeStyle = accent;
  ctx.lineWidth = 6;
  ctx.strokeRect(6, 6, 244, 116);
  ctx.fillStyle = accent;
  ctx.font = '700 54px "Segoe UI", sans-serif';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.fillText(label, 128, 66);
  const tex = new THREE.CanvasTexture(c);
  tex.colorSpace = THREE.SRGBColorSpace;
  return tex;
}

export function createProceduralTextures(): ProceduralTextureSet {
  const ceramic = createMaatCeramicTextures();
  const trav = createTravertineTextures();
  const concrete = createRibbedConcreteTextures();

  return {
    maatCeramic: ceramic.color,
    maatCeramicBump: ceramic.bump,
    travertine: trav.color,
    travertineBump: trav.bump,
    ribbedConcrete: concrete.color,
    ribbedConcreteBump: concrete.bump,
    obsidianTile: createObsidianTileTexture(),
    warmWood: createWarmWoodTexture(),
    brushedBrass: createBrushedBrassTexture(),
    terrazzoLight: createTerrazzoTexture('#dfd5c3', 'rgba(130, 112, 88, 0.25)', 'rgba(186, 145, 68, 0.45)'),
    terrazzoDark: createTerrazzoTexture('#2b303b', 'rgba(15, 18, 24, 0.38)', 'rgba(208, 164, 82, 0.36)'),
    waterBump: createWaterBumpTexture(),
    starMap: createStarMapTexture(),
  };
}
