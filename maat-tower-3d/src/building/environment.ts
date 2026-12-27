import * as THREE from 'three';
import { ProceduralTextureSet } from '../textures';
import { TOTAL_BUILDING_HEIGHT } from '../types';

export interface EnvironmentSystem {
  group: THREE.Group;
  sunLight: THREE.DirectionalLight;
  hemiLight: THREE.HemisphereLight;
  fillLight: THREE.DirectionalLight;
  skyBeacon: THREE.Mesh;
  update: (dt: number, elapsed: number, maatRatio: number, beaconActive: boolean) => void;
}

const SKY_VERT = /* glsl */ `
varying vec3 vWorldPos;
void main() {
  vec4 wp = modelMatrix * vec4(position, 1.0);
  vWorldPos = wp.xyz;
  gl_Position = projectionMatrix * viewMatrix * wp;
}
`;

const SKY_FRAG = /* glsl */ `
uniform vec3 uTopColor;
uniform vec3 uMidColor;
uniform vec3 uHorizonColor;
uniform vec3 uSunDir;
uniform float uMaat;
varying vec3 vWorldPos;

void main() {
  vec3 dir = normalize(vWorldPos);
  float h = clamp(dir.y, -0.2, 1.0);
  vec3 col = mix(uHorizonColor, uMidColor, smoothstep(-0.02, 0.28, h));
  col = mix(col, uTopColor, smoothstep(0.24, 0.85, h));

  // Disco solar + halo atmosférico
  float sunAmt = max(dot(dir, normalize(uSunDir)), 0.0);
  vec3 sunTint = mix(vec3(0.95, 0.42, 0.28), vec3(1.0, 0.86, 0.52), uMaat);
  col += sunTint * pow(sunAmt, 14.0) * (0.35 + uMaat * 0.35);
  col += vec3(1.0, 0.96, 0.84) * smoothstep(0.9965, 0.9992, sunAmt) * (0.85 + uMaat * 0.4);

  gl_FragColor = vec4(col, 1.0);
}
`;

export function createEnvironment(scene: THREE.Scene, textures: ProceduralTextureSet): EnvironmentSystem {
  const group = new THREE.Group();
  group.name = 'Environment';

  // Céu dinâmico (Shader Dome)
  const skyUniforms = {
    uTopColor: { value: new THREE.Color(0x162244) },
    uMidColor: { value: new THREE.Color(0x313860) },
    uHorizonColor: { value: new THREE.Color(0x824754) },
    uSunDir: { value: new THREE.Vector3(0.62, 0.24, -0.74).normalize() },
    uMaat: { value: 0 },
  };
  const skyGeo = new THREE.SphereGeometry(280, 32, 24);
  const skyMat = new THREE.ShaderMaterial({
    vertexShader: SKY_VERT,
    fragmentShader: SKY_FRAG,
    uniforms: skyUniforms,
    side: THREE.BackSide,
    depthWrite: false,
  });
  const skyDome = new THREE.Mesh(skyGeo, skyMat);
  group.add(skyDome);

  // Luzes principais
  const hemiLight = new THREE.HemisphereLight(0xa3bce8, 0x4f3d32, 0.95);
  scene.add(hemiLight);

  const sunLight = new THREE.DirectionalLight(0xffc38e, 1.95);
  sunLight.position.set(48, 62, 34);
  sunLight.castShadow = true;
  sunLight.shadow.mapSize.set(1024, 1024);
  sunLight.shadow.camera.near = 10;
  sunLight.shadow.camera.far = 180;
  sunLight.shadow.camera.left = -46;
  sunLight.shadow.camera.right = 46;
  sunLight.shadow.camera.top = 72;
  sunLight.shadow.camera.bottom = -16;
  sunLight.shadow.bias = -0.0006;
  scene.add(sunLight);

  const fillLight = new THREE.DirectionalLight(0x83abdf, 0.78);
  fillLight.position.set(-42, 32, 36);
  scene.add(fillLight);

  // Esplanada ribeirinha esculpida (inspiração MAAT / Beira-rio)
  const plazaMat = new THREE.MeshStandardMaterial({
    map: textures.travertine,
    bumpMap: textures.travertineBump,
    bumpScale: 0.08,
    roughness: 0.76,
    metalness: 0.05,
  });
  const plaza = new THREE.Mesh(new THREE.BoxGeometry(58, 1.4, 48), plazaMat);
  plaza.position.set(0, -0.72, 2);
  plaza.receiveShadow = true;
  group.add(plaza);

  // Escadaria cerâmica ondulada descendo para o espelho do rio na frente do prédio
  const stepMat = new THREE.MeshStandardMaterial({
    map: textures.maatCeramic,
    bumpMap: textures.maatCeramicBump,
    bumpScale: 0.05,
    roughness: 0.35,
    metalness: 0.1,
  });
  for (let i = 0; i < 4; i++) {
    const step = new THREE.Mesh(new THREE.BoxGeometry(58 - i * 1.4, 0.38, 2.2), stepMat);
    step.position.set(0, -0.25 - i * 0.36, 26.8 + i * 1.85);
    step.receiveShadow = true;
    group.add(step);
  }

  // Calçadão com faixas douradas de latão levando ao Átrio
  const brassMat = new THREE.MeshStandardMaterial({
    map: textures.brushedBrass,
    roughness: 0.28,
    metalness: 0.85,
  });
  for (const x of [-4.2, 4.2]) {
    const strip = new THREE.Mesh(new THREE.BoxGeometry(0.18, 0.05, 16), brassMat);
    strip.position.set(x, 0.01, 18.2);
    group.add(strip);
  }

  // Balizadores luminosos arquitetônicos na esplanada
  const bollardMat = new THREE.MeshStandardMaterial({ color: 0x262932, roughness: 0.5, metalness: 0.7 });
  const glowMat = new THREE.MeshStandardMaterial({
    color: 0xffd788,
    emissive: 0xe6a846,
    emissiveIntensity: 1.6,
    roughness: 0.2,
  });
  for (const x of [-15, -7.5, 7.5, 15]) {
    for (const z of [16, 23]) {
      const post = new THREE.Mesh(new THREE.CylinderGeometry(0.14, 0.16, 1.05, 10), bollardMat);
      post.position.set(x, 0.52, z);
      post.castShadow = true;
      group.add(post);

      const cap = new THREE.Mesh(new THREE.CylinderGeometry(0.13, 0.13, 0.18, 10), glowMat);
      cap.position.set(x, 1.08, z);
      group.add(cap);
    }
  }

  // Ciprestes e oliveiras arquitetônicas estilizadas nos flancos da praça
  const planterMat = new THREE.MeshStandardMaterial({
    map: textures.ribbedConcrete,
    roughness: 0.82,
  });
  const trunkMat = new THREE.MeshStandardMaterial({ color: 0x5c4330, roughness: 0.9 });
  const foliageMat = new THREE.MeshStandardMaterial({ color: 0x355c47, roughness: 0.75 });
  const treeCoords: [number, number, number][] = [
    [-22, 0, 12],
    [-22, 0, 2],
    [-22, 0, -9],
    [22, 0, 12],
    [22, 0, 2],
    [22, 0, -9],
  ];
  for (const [tx, ty, tz] of treeCoords) {
    const planter = new THREE.Mesh(new THREE.CylinderGeometry(1.5, 1.7, 0.8, 12), planterMat);
    planter.position.set(tx, ty + 0.4, tz);
    planter.castShadow = true;
    planter.receiveShadow = true;
    group.add(planter);

    const trunk = new THREE.Mesh(new THREE.CylinderGeometry(0.16, 0.24, 2.3, 8), trunkMat);
    trunk.position.set(tx, ty + 1.8, tz);
    trunk.castShadow = true;
    group.add(trunk);

    const crown = new THREE.Mesh(new THREE.ConeGeometry(1.15, 4.2, 8), foliageMat);
    crown.position.set(tx, ty + 4.4, tz);
    crown.castShadow = true;
    group.add(crown);
  }

  // Superfície do Rio Tejo/Nilo estilizado envolvendo a esplanada
  const waterMat = new THREE.MeshStandardMaterial({
    color: 0x16314a,
    bumpMap: textures.waterBump,
    bumpScale: 0.22,
    roughness: 0.14,
    metalness: 0.78,
  });
  const water = new THREE.Mesh(new THREE.PlaneGeometry(520, 520), waterMat);
  water.rotation.x = -Math.PI / 2;
  water.position.y = -1.65;
  water.receiveShadow = true;
  group.add(water);

  // Horizonte urbano minimalista distante & ponte pênsil ao fundo (atmosfera não genérica)
  const skylineMat = new THREE.MeshStandardMaterial({
    color: 0x181f31,
    roughness: 0.85,
    metalness: 0.15,
  });
  const skylineGroup = new THREE.Group();
  for (let i = 0; i < 36; i++) {
    const angle = (i / 36) * Math.PI * 2;
    const dist = 118 + (i % 5) * 14;
    const h = 8 + ((i * 19) % 26);
    const w = 5 + (i % 4) * 3;
    const b = new THREE.Mesh(new THREE.BoxGeometry(w, h, w), skylineMat);
    b.position.set(Math.cos(angle) * dist, h / 2 - 2, Math.sin(angle) * dist);
    skylineGroup.add(b);
  }
  // Pilares de ponte distante no horizonte esquerdo
  for (const px of [-96, -54]) {
    const tower = new THREE.Mesh(new THREE.BoxGeometry(2.4, 38, 2.4), skylineMat);
    tower.position.set(px, 16, -98);
    skylineGroup.add(tower);
  }
  const deck = new THREE.Mesh(new THREE.BoxGeometry(130, 1.4, 3.2), skylineMat);
  deck.position.set(-75, 11, -98);
  skylineGroup.add(deck);
  group.add(skylineGroup);

  // Farol Celeste vertical (acende quando a Coroa Solar no 10º andar desperta)
  const beaconMat = new THREE.MeshBasicMaterial({
    color: 0xffdf80,
    transparent: true,
    opacity: 0.0,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
    side: THREE.DoubleSide,
  });
  const skyBeacon = new THREE.Mesh(new THREE.CylinderGeometry(1.1, 2.4, 150, 24, 1, true), beaconMat);
  skyBeacon.position.set(0, TOTAL_BUILDING_HEIGHT + 73, 0.3);
  group.add(skyBeacon);

  scene.add(group);

  // Cores-alvo para interpolação Isfet -> Maat
  const cTopIsfet = new THREE.Color(0x162244);
  const cTopMaat = new THREE.Color(0x2163a3);
  const cMidIsfet = new THREE.Color(0x313860);
  const cMidMaat = new THREE.Color(0x5b99c7);
  const cHorIsfet = new THREE.Color(0x824754);
  const cHorMaat = new THREE.Color(0xf8cf82);

  const fogIsfet = new THREE.Color(0x282a42);
  const fogMaat = new THREE.Color(0xcfc2ae);

  const sunIsfet = new THREE.Color(0xffa97a);
  const sunMaat = new THREE.Color(0xfff3cf);

  const waterIsfet = new THREE.Color(0x193754);
  const waterMaat = new THREE.Color(0x216885);

  const fog = new THREE.FogExp2(fogIsfet.getHex(), 0.0034);
  scene.fog = fog;

  let currentBeaconAlpha = 0;

  return {
    group,
    sunLight,
    hemiLight,
    fillLight,
    skyBeacon,
    update(dt, elapsed, maatRatio, beaconActive) {
      const m = THREE.MathUtils.clamp(maatRatio, 0, 1);

      // Céu & névoa evoluem conforme os andares entram em Maat
      skyUniforms.uTopColor.value.copy(cTopIsfet).lerp(cTopMaat, m);
      skyUniforms.uMidColor.value.copy(cMidIsfet).lerp(cMidMaat, m);
      skyUniforms.uHorizonColor.value.copy(cHorIsfet).lerp(cHorMaat, m);
      skyUniforms.uMaat.value = m;

      fog.color.copy(fogIsfet).lerp(fogMaat, m);
      fog.density = THREE.MathUtils.lerp(0.0034, 0.0020, m);

      sunLight.color.copy(sunIsfet).lerp(sunMaat, m);
      sunLight.intensity = THREE.MathUtils.lerp(1.9, 2.45, m);
      hemiLight.intensity = THREE.MathUtils.lerp(0.95, 1.2, m);

      waterMat.color.copy(waterIsfet).lerp(waterMaat, m);
      textures.waterBump.offset.set(elapsed * 0.024, elapsed * 0.016);

      // Farol da Coroa Solar
      const targetAlpha = beaconActive ? 0.42 + Math.sin(elapsed * 2.5) * 0.08 : 0;
      currentBeaconAlpha = THREE.MathUtils.lerp(currentBeaconAlpha, targetAlpha, Math.min(1, dt * 2.5));
      beaconMat.opacity = currentBeaconAlpha;
      skyBeacon.visible = currentBeaconAlpha > 0.005;
      skyBeacon.rotation.y = elapsed * 0.4;
    },
  };
}
