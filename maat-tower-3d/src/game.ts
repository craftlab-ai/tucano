import * as THREE from 'three';
import { MaatAudioEngine } from './audio';
import { createEnvironment, EnvironmentSystem } from './building/environment';
import { buildLowerFloors } from './building/floorsLower';
import { buildUpperFloors } from './building/floorsUpper';
import { BuildingCore, buildTowerStructure } from './building/structure';
import { ArchitectPlayer } from './player';
import { createProceduralTextures } from './textures';
import {
  CameraMode,
  ELEVATOR_POS,
  FLOORS_META,
  FloorInstance,
  Interactable,
  STAIR_POS,
  TOTAL_BUILDING_HEIGHT,
} from './types';

export class MaatTowerGame {
  private renderer: THREE.WebGLRenderer;
  private scene: THREE.Scene;
  private camera: THREE.PerspectiveCamera;
  private audio: MaatAudioEngine;
  private env: EnvironmentSystem;
  private core: BuildingCore;
  private floors: FloorInstance[];
  private player: ArchitectPlayer;

  private mode: CameraMode = 'title';
  private isFirstPerson = false;
  private cutawayEnabled = false;
  private cutawayProgress = 0;

  // Câmera Exploração
  private camYaw = 0;
  private camPitch = 0.16;
  private camDist = 6.2;
  private snapCameraNextFrame = true;

  // Câmera Maquete Orbital
  private dioramaAngle = 0.56;
  private dioramaPitch = 0.2;
  private dioramaDist = 80;
  private dioramaTargetY = 28;

  // Apenas 2 luzes dinâmicas eficientes que acompanham o pavimento em foco
  private floorLightA: THREE.PointLight;
  private floorLightB: THREE.PointLight;

  // Estado de entrada
  private keys = new Set<string>();
  private isDragging = false;
  private dragMoved = false;
  private lastPointerX = 0;
  private lastPointerY = 0;
  private raycaster = new THREE.Raycaster();

  // Estado de jogo
  private solvedFloors = new Set<number>();
  private relicsCollected = 0;
  private elevatorY = 0;
  private elevatorFloor = 1;
  private startTime = performance.now();
  private victoryShown = false;
  private activeInteractable: Interactable | null = null;
  private toastTimeout: number | null = null;
  private lastFrameTime = performance.now();
  private elapsed = 0;

  // Elementos DOM
  private canvas: HTMLCanvasElement;
  private elTitle = document.getElementById('title-screen')!;
  private elHud = document.getElementById('hud')!;
  private elModeBadge = document.getElementById('hud-mode-badge')!;
  private elRelics = document.getElementById('hud-relics')!;
  private elFloorNum = document.getElementById('hud-floor-num')!;
  private elFloorName = document.getElementById('hud-floor-name')!;
  private elFloorSubtitle = document.getElementById('hud-floor-subtitle')!;
  private elFloorStatus = document.getElementById('hud-floor-status')!;
  private elObjective = document.getElementById('hud-objective')!;
  private elProgressDetail = document.getElementById('hud-progress-detail')!;
  private elMaatPct = document.getElementById('hud-maat-pct')!;
  private elMaatFill = document.getElementById('hud-maat-fill')!;
  private elMaatNeedle = document.getElementById('hud-maat-needle')!;
  private elAtmoLabel = document.getElementById('hud-atmosphere-label')!;
  private elFloorsDone = document.getElementById('hud-floors-done')!;
  private elElevPos = document.getElementById('hud-elev-pos')!;
  private elRailList = document.getElementById('floor-rail-list')!;
  private elToast = document.getElementById('toast-banner')!;
  private elPrompt = document.getElementById('interact-prompt')!;
  private elPromptText = document.getElementById('interact-text')!;
  private elHelpModal = document.getElementById('help-modal')!;
  private elHelpGrid = document.getElementById('help-floors-grid')!;
  private elVictoryModal = document.getElementById('victory-modal')!;

  private railButtons = new Map<number, HTMLButtonElement>();

  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas;

    this.renderer = new THREE.WebGLRenderer({
      canvas,
      antialias: true,
      powerPreference: 'high-performance',
    });
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    this.renderer.setSize(window.innerWidth, window.innerHeight);
    this.renderer.shadowMap.enabled = true;
    this.renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    this.renderer.toneMapping = THREE.ACESFilmicToneMapping;
    this.renderer.toneMappingExposure = 1.12;

    this.scene = new THREE.Scene();
    this.camera = new THREE.PerspectiveCamera(52, window.innerWidth / window.innerHeight, 0.15, 650);

    this.audio = new MaatAudioEngine();
    const textures = createProceduralTextures();

    this.env = createEnvironment(this.scene, textures);
    this.core = buildTowerStructure(this.scene, textures);

    const buildCtx = {
      textures,
      audio: this.audio,
      onFloorSolved: (floorNumber: number) => this.handleFloorSolved(floorNumber),
      onToast: (msg: string, tone?: 'gold' | 'info' | 'warn') => this.showToast(msg, tone),
      getSolvedLowerCount: () => {
        let c = 0;
        for (let f = 1; f <= 9; f++) if (this.solvedFloors.has(f)) c++;
        return c;
      },
      onVictoryTriggered: () => this.handleVictory(),
    };

    this.floors = [...buildLowerFloors(buildCtx), ...buildUpperFloors(buildCtx)];
    for (const fl of this.floors) {
      this.scene.add(fl.root);
      // Adiciona pontos interativos do Elevador e Escada em cada andar
      fl.interactables.push({
        id: `elev-${fl.meta.number}`,
        floor: fl.meta.number,
        mesh: this.core.elevatorCabin,
        position: new THREE.Vector3(ELEVATOR_POS.x, fl.meta.footprint.y + 1.2, ELEVATOR_POS.z + 2.1),
        radius: 2.5,
        getLabel: () => {
          const next = fl.meta.number < 10 ? fl.meta.number + 1 : 1;
          return `Elevador Panorâmico → Andar ${String(next).padStart(2, '0')} (ou teclas 1–0)`;
        },
        onInteract: () => {
          const next = fl.meta.number < 10 ? fl.meta.number + 1 : 1;
          this.travelToFloor(next);
        },
      });
      if (fl.meta.number < 10) {
        fl.interactables.push({
          id: `stair-${fl.meta.number}`,
          floor: fl.meta.number,
          mesh: this.core.root,
          position: new THREE.Vector3(STAIR_POS.x, fl.meta.footprint.y + 1.2, STAIR_POS.z + 2.2),
          radius: 2.5,
          getLabel: () => `Subir Escada Helicoidal → Andar ${String(fl.meta.number + 1).padStart(2, '0')}`,
          onInteract: () => {
            this.audio.playMechanismClick();
            this.player.teleportToFloor(fl.meta.number + 1);
            this.elevatorFloor = this.player.currentFloor;
            this.elevatorY = FLOORS_META[this.player.currentFloor - 1].footprint.y;
            this.onFloorChanged(this.player.currentFloor);
          },
        });
      }
    }

    this.player = new ArchitectPlayer(this.scene);

    this.floorLightA = new THREE.PointLight(0xffe6ba, 38, 30, 1.5);
    this.floorLightB = new THREE.PointLight(0xffe6ba, 38, 30, 1.5);
    this.floorLightA.position.set(-5, 4.5, 3);
    this.floorLightB.position.set(5, 4.5, 3);
    this.scene.add(this.floorLightA, this.floorLightB);

    this.buildRailUI();
    this.buildHelpModalUI();
    this.bindEvents();
    this.updateHUD();
    this.exposeDebugApi();

    this.lastFrameTime = performance.now();
    requestAnimationFrame(() => this.loop());
  }

  private exposeDebugApi(): void {
    (window as unknown as Record<string, unknown>).__MAAT__ = {
      setMode: (m: CameraMode) => this.setMode(m),
      goToFloor: (n: number) => {
        this.player.teleportToFloor(n);
        this.elevatorFloor = n;
        this.elevatorY = FLOORS_META[n - 1].footprint.y;
        this.dioramaTargetY = FLOORS_META[n - 1].footprint.y + 2.5;
        this.camYaw = 0;
        this.camPitch = 0.16;
        this.snapCameraNextFrame = true;
        this.onFloorChanged(n);
      },
      setCutaway: (on: boolean) => {
        this.cutawayEnabled = on;
        this.cutawayProgress = on ? 1 : 0;
        this.updateHUD();
      },
      setDioramaCamera: (angle: number, dist: number, targetY: number, pitch = 0.2) => {
        this.dioramaAngle = angle;
        this.dioramaDist = dist;
        this.dioramaTargetY = targetY;
        this.dioramaPitch = pitch;
        this.snapCameraNextFrame = true;
      },
      interactNear: (id: string) => {
        const floor = this.floors[this.player.currentFloor - 1];
        const found = floor.interactables.find((it) => it.id === id);
        if (found) {
          found.onInteract();
          this.updateHUD();
        }
      },
      getState: () => ({
        mode: this.mode,
        floor: this.player.currentFloor,
        cutaway: this.cutawayEnabled,
        solved: Array.from(this.solvedFloors),
        relics: this.relicsCollected,
      }),
    };
  }

  private buildRailUI(): void {
    this.elRailList.innerHTML = '';
    // Do 10º andar (topo) ao 1º andar (base)
    for (let i = FLOORS_META.length - 1; i >= 0; i--) {
      const meta = FLOORS_META[i];
      const btn = document.createElement('button');
      btn.className = 'rail-floor-btn';
      btn.dataset.floor = String(meta.number);
      btn.title = `${meta.code} — ${meta.name} (${meta.subtitle})`;
      btn.innerHTML = `
        <span class="rail-code">${meta.code}</span>
        <span class="rail-name">${meta.name}</span>
        <span class="rail-dot"></span>
      `;
      btn.addEventListener('click', () => {
        this.audio.unlock();
        if (this.mode === 'diorama') {
          this.dioramaTargetY = meta.footprint.y + meta.footprint.height * 0.5;
          this.player.teleportToFloor(meta.number);
          this.elevatorFloor = meta.number;
          this.elevatorY = meta.footprint.y;
          this.onFloorChanged(meta.number);
        } else {
          this.travelToFloor(meta.number);
        }
      });
      this.elRailList.appendChild(btn);
      this.railButtons.set(meta.number, btn);
    }
  }

  private buildHelpModalUI(): void {
    this.elHelpGrid.innerHTML = '';
    for (const meta of FLOORS_META) {
      const card = document.createElement('div');
      card.className = 'help-floor-item';
      card.dataset.floor = String(meta.number);
      card.innerHTML = `
        <div class="help-floor-top">
          <span class="help-code">${meta.code}</span>
          <strong>${meta.name}</strong>
          <span class="help-tag">${meta.themeTag}</span>
        </div>
        <p>${meta.objective}</p>
      `;
      card.addEventListener('click', () => {
        this.elHelpModal.classList.add('hidden');
        this.travelToFloor(meta.number);
      });
      this.elHelpGrid.appendChild(card);
    }
  }

  private bindEvents(): void {
    window.addEventListener('resize', () => {
      this.camera.aspect = window.innerWidth / window.innerHeight;
      this.camera.updateProjectionMatrix();
      this.renderer.setSize(window.innerWidth, window.innerHeight);
    });

    // Botões da Tela Inicial
    document.getElementById('btn-start-game')!.addEventListener('click', () => {
      this.audio.unlock();
      this.startTime = performance.now();
      this.setMode('explore');
      this.showToast('Bem-vindo ao Edifício MAAT. Restaure o equilíbrio nos 10 pavimentos.', 'gold');
    });

    document.getElementById('btn-start-diorama')!.addEventListener('click', () => {
      this.audio.unlock();
      this.startTime = performance.now();
      this.cutawayEnabled = true;
      this.setMode('diorama');
      this.showToast('Modo Maquete 3D ativo — clique em um pavimento para visitar ou pressione TAB para entrar.', 'info');
    });

    // Botões do HUD inferior
    document.getElementById('btn-toggle-mode')!.addEventListener('click', () => {
      this.audio.unlock();
      this.setMode(this.mode === 'explore' ? 'diorama' : 'explore');
    });

    document.getElementById('btn-toggle-cutaway')!.addEventListener('click', () => {
      this.audio.unlock();
      this.cutawayEnabled = !this.cutawayEnabled;
      this.audio.playMechanismClick();
      this.updateHUD();
    });

    document.getElementById('btn-toggle-fp')!.addEventListener('click', () => {
      this.audio.unlock();
      this.isFirstPerson = !this.isFirstPerson;
      this.player.setVisibleForFirstPerson(this.isFirstPerson && this.mode === 'explore');
      this.updateHUD();
    });

    document.getElementById('btn-call-elev')!.addEventListener('click', () => {
      this.audio.unlock();
      const next = this.player.currentFloor < 10 ? this.player.currentFloor + 1 : 1;
      this.travelToFloor(next);
    });

    document.getElementById('btn-toggle-audio')!.addEventListener('click', () => {
      this.audio.unlock();
      this.audio.toggleMute();
      this.updateHUD();
    });

    document.getElementById('btn-toggle-help')!.addEventListener('click', () => {
      this.elHelpModal.classList.toggle('hidden');
    });

    document.getElementById('btn-close-help')!.addEventListener('click', () => {
      this.elHelpModal.classList.add('hidden');
    });
    document.getElementById('btn-close-help-2')!.addEventListener('click', () => {
      this.elHelpModal.classList.add('hidden');
    });

    document.getElementById('btn-victory-diorama')!.addEventListener('click', () => {
      this.elVictoryModal.classList.add('hidden');
      this.cutawayEnabled = false;
      this.setMode('diorama');
      this.dioramaDist = 72;
      this.dioramaTargetY = 30;
    });
    document.getElementById('btn-victory-continue')!.addEventListener('click', () => {
      this.elVictoryModal.classList.add('hidden');
    });

    // Teclado
    window.addEventListener('keydown', (e) => {
      if (this.mode === 'title') return;
      this.keys.add(e.code);

      if (e.code === 'Tab') {
        e.preventDefault();
        this.audio.unlock();
        this.setMode(this.mode === 'explore' ? 'diorama' : 'explore');
      } else if (e.code === 'KeyC') {
        this.cutawayEnabled = !this.cutawayEnabled;
        this.audio.playMechanismClick();
        this.updateHUD();
      } else if (e.code === 'KeyV') {
        this.isFirstPerson = !this.isFirstPerson;
        this.player.setVisibleForFirstPerson(this.isFirstPerson && this.mode === 'explore');
        this.updateHUD();
      } else if (e.code === 'KeyM') {
        this.audio.unlock();
        this.audio.toggleMute();
        this.updateHUD();
      } else if (e.code === 'KeyH') {
        this.elHelpModal.classList.toggle('hidden');
      } else if (e.code === 'Escape') {
        this.elHelpModal.classList.add('hidden');
      } else if (e.code === 'KeyE') {
        this.audio.unlock();
        this.tryInteract();
      } else if (e.code === 'KeyF') {
        this.audio.unlock();
        const next = this.player.currentFloor < 10 ? this.player.currentFloor + 1 : 1;
        this.travelToFloor(next);
      } else if (e.code.startsWith('Digit')) {
        const digit = Number(e.code.replace('Digit', ''));
        const target = digit === 0 ? 10 : digit;
        if (target >= 1 && target <= 10) {
          this.audio.unlock();
          this.travelToFloor(target);
        }
      }
    });

    window.addEventListener('keyup', (e) => {
      this.keys.delete(e.code);
    });

    // Mouse: arrastar para girar câmera, scroll para zoom, clique curto para interagir / selecionar andar
    this.canvas.addEventListener('pointerdown', (e) => {
      if (this.mode === 'title') return;
      this.audio.unlock();
      this.isDragging = true;
      this.dragMoved = false;
      this.lastPointerX = e.clientX;
      this.lastPointerY = e.clientY;
    });

    window.addEventListener('pointermove', (e) => {
      if (!this.isDragging || this.mode === 'title') return;
      const dx = e.clientX - this.lastPointerX;
      const dy = e.clientY - this.lastPointerY;
      if (Math.hypot(dx, dy) > 4) this.dragMoved = true;
      this.lastPointerX = e.clientX;
      this.lastPointerY = e.clientY;

      if (this.mode === 'explore') {
        this.camYaw -= dx * 0.0055;
        this.camPitch = THREE.MathUtils.clamp(this.camPitch + dy * 0.0045, -0.25, 0.92);
      } else if (this.mode === 'diorama') {
        this.dioramaAngle -= dx * 0.006;
        this.dioramaPitch = THREE.MathUtils.clamp(this.dioramaPitch + dy * 0.0045, 0.04, 1.05);
      }
    });

    window.addEventListener('pointerup', (e) => {
      if (!this.isDragging) return;
      this.isDragging = false;
      if (!this.dragMoved && this.mode !== 'title') {
        this.handleCanvasClick(e.clientX, e.clientY);
      }
    });

    this.canvas.addEventListener(
      'wheel',
      (e) => {
        if (this.mode === 'title') return;
        e.preventDefault();
        if (this.mode === 'explore') {
          this.camDist = THREE.MathUtils.clamp(this.camDist + e.deltaY * 0.006, 3.6, 13.5);
        } else if (this.mode === 'diorama') {
          this.dioramaDist = THREE.MathUtils.clamp(this.dioramaDist + e.deltaY * 0.04, 24, 105);
        }
      },
      { passive: false }
    );
  }

  private handleCanvasClick(clientX: number, clientY: number): void {
    const ndc = new THREE.Vector2(
      (clientX / window.innerWidth) * 2 - 1,
      -(clientY / window.innerHeight) * 2 + 1
    );
    this.raycaster.setFromCamera(ndc, this.camera);

    if (this.mode === 'diorama') {
      const hits = this.raycaster.intersectObjects(this.core.clickableFloorSlabs, false);
      if (hits.length > 0) {
        const fNum = hits[0].object.userData.floorNumber as number;
        if (fNum >= 1 && fNum <= 10) {
          this.player.teleportToFloor(fNum);
          this.elevatorFloor = fNum;
          this.elevatorY = FLOORS_META[fNum - 1].footprint.y;
          this.dioramaTargetY = FLOORS_META[fNum - 1].footprint.y + 2.6;
          this.onFloorChanged(fNum);
          this.showToast(`Pavimento ${String(fNum).padStart(2, '0')} em foco — pressione TAB para entrar.`, 'info');
        }
      }
      return;
    }

    if (this.mode === 'explore') {
      // Se clicou em um mecanismo próximo, ou tem interação ativa, executa!
      const floor = this.floors[this.player.currentFloor - 1];
      const targets = floor.interactables.map((it) => it.mesh);
      const hits = this.raycaster.intersectObjects(targets, true);
      if (hits.length > 0) {
        const hitObj = hits[0].object;
        const found = floor.interactables.find((it) => {
          let cur: THREE.Object3D | null = hitObj;
          while (cur) {
            if (cur === it.mesh) return true;
            cur = cur.parent;
          }
          return false;
        });
        if (found) {
          const dist = this.player.position.distanceTo(found.position);
          if (dist < found.radius + 3.2) {
            if (!found.isAvailable || found.isAvailable()) {
              found.onInteract();
              this.updateHUD();
              return;
            }
          } else {
            this.showToast('Aproxime-se um pouco mais para operar este mecanismo.', 'info');
            return;
          }
        }
      }
      if (this.activeInteractable) {
        this.tryInteract();
      }
    }
  }

  private setMode(next: CameraMode): void {
    this.mode = next;
    this.elTitle.classList.toggle('hidden', next !== 'title');
    this.elHud.classList.toggle('hidden', next === 'title');
    this.player.setVisibleForFirstPerson(this.isFirstPerson && next === 'explore');
    this.snapCameraNextFrame = true;

    if (next === 'diorama') {
      this.dioramaTargetY = 28;
      this.dioramaDist = 80;
    } else if (next === 'explore') {
      this.camYaw = 0;
      this.camPitch = 0.16;
    }
    this.updateHUD();
  }

  private travelToFloor(targetFloor: number): void {
    if (this.player.isRidingElevator) return;
    if (targetFloor === this.player.currentFloor) {
      this.showToast(`Você já está no Andar ${String(targetFloor).padStart(2, '0')}.`, 'info');
      return;
    }

    this.audio.playElevatorMove();
    this.showToast(`Elevador panorâmico indo para o Andar ${String(targetFloor).padStart(2, '0')}...`, 'info');

    this.player.startElevatorRide(targetFloor, (arrivedFloor) => {
      this.elevatorFloor = arrivedFloor;
      this.elevatorY = FLOORS_META[arrivedFloor - 1].footprint.y;
      this.audio.playElevatorBell();
      this.onFloorChanged(arrivedFloor);
    });
  }

  private onFloorChanged(floorNumber: number): void {
    this.audio.updateAmbience(floorNumber, this.solvedFloors.size / 10);
    this.updateHUD();
  }

  private handleFloorSolved(floorNumber: number): void {
    if (this.solvedFloors.has(floorNumber)) return;
    this.solvedFloors.add(floorNumber);

    // Atualiza faixa luminosa externa do pavimento para dourado de Maat!
    const beacon = this.core.floorStatusBeacons.get(floorNumber);
    if (beacon) {
      beacon.color.setHex(0xffe07a);
      beacon.emissive.setHex(0xf4bc3d);
      beacon.emissiveIntensity = 1.8;
    }

    if (floorNumber < 10) {
      this.audio.playFloorBalanced();
      const meta = FLOORS_META[floorNumber - 1];
      this.showToast(`Andar ${meta.code} (${meta.name}) equilibrado em Maat!`, 'gold');
    }
    this.audio.updateAmbience(this.player.currentFloor, this.solvedFloors.size / 10);
    this.updateHUD();
  }

  private handleVictory(): void {
    if (this.victoryShown) return;
    this.victoryShown = true;
    this.audio.playVictoryFanfare();
    const secs = Math.floor((performance.now() - this.startTime) / 1000);
    const mm = String(Math.floor(secs / 60)).padStart(2, '0');
    const ss = String(secs % 60).padStart(2, '0');
    document.getElementById('vic-time')!.textContent = `${mm}:${ss}`;
    document.getElementById('vic-relics')!.textContent = `${this.relicsCollected} / 10`;
    setTimeout(() => {
      this.elVictoryModal.classList.remove('hidden');
    }, 950);
  }

  private tryInteract(): void {
    if (this.mode !== 'explore' || this.player.isRidingElevator) return;
    if (this.activeInteractable) {
      this.activeInteractable.onInteract();
      this.updateHUD();
    }
  }

  private showToast(message: string, tone: 'gold' | 'info' | 'warn' = 'info'): void {
    this.elToast.textContent = message;
    this.elToast.className = `toast-banner ${tone}`;
    if (this.toastTimeout) window.clearTimeout(this.toastTimeout);
    this.toastTimeout = window.setTimeout(() => {
      this.elToast.classList.add('hidden');
    }, 3600);
  }

  private updateHUD(): void {
    const fNum = this.player.currentFloor;
    const floor = this.floors[fNum - 1];
    const meta = floor.meta;
    const solved = floor.isSolved();
    const totalSolved = this.solvedFloors.size;
    const maatPct = Math.round((totalSolved / 10) * 100);

    this.elModeBadge.textContent = this.mode === 'diorama' ? 'MAQUETE 3D' : this.isFirstPerson ? '1ª PESSOA' : 'EXPLORAÇÃO';
    this.elRelics.textContent = `✦ ${this.relicsCollected}/10 Penas`;
    this.elFloorNum.textContent = meta.code;
    this.elFloorName.textContent = meta.name;
    this.elFloorSubtitle.textContent = meta.subtitle;

    this.elFloorStatus.textContent = solved ? 'MAAT' : 'ISFET';
    this.elFloorStatus.className = `floor-status ${solved ? 'solved' : 'pending'}`;

    this.elObjective.textContent = solved ? meta.completedText : meta.objective;
    this.elProgressDetail.textContent = floor.getProgressText();

    this.elMaatPct.textContent = `${maatPct}%`;
    this.elMaatFill.style.width = `${maatPct}%`;
    this.elMaatNeedle.style.left = `${maatPct}%`;
    this.elFloorsDone.textContent = `${totalSolved} / 10 andares equilibrados`;
    this.elAtmoLabel.textContent =
      maatPct >= 100
        ? 'Aurora de Maat Pleno'
        : maatPct >= 60
        ? 'Alvorada Dourada'
        : maatPct >= 30
        ? 'Transição do Crepúsculo'
        : 'Crepúsculo de Isfet';

    this.elElevPos.textContent = `ELV ${String(this.elevatorFloor).padStart(2, '0')}`;

    document.getElementById('lbl-toggle-mode')!.textContent =
      this.mode === 'explore' ? 'Modo Maquete' : 'Explorar Dentro';
    document.getElementById('lbl-toggle-cutaway')!.textContent = this.cutawayEnabled
      ? 'Fechar Fachada'
      : 'Corte Frontal';
    document.getElementById('lbl-toggle-fp')!.textContent = this.isFirstPerson ? '1ª Pessoa' : '3ª Pessoa';
    document.getElementById('lbl-toggle-audio')!.textContent = this.audio.isMuted() ? 'Som: OFF' : 'Som: ON';

    document.getElementById('btn-toggle-cutaway')!.classList.toggle('active', this.cutawayEnabled);
    document.getElementById('btn-toggle-mode')!.classList.toggle('active', this.mode === 'diorama');

    for (const [n, btn] of this.railButtons.entries()) {
      btn.classList.toggle('current', n === fNum);
      btn.classList.toggle('solved', this.solvedFloors.has(n));
    }

    // Atualiza cards do guia
    this.elHelpGrid.querySelectorAll<HTMLElement>('.help-floor-item').forEach((card) => {
      const n = Number(card.dataset.floor);
      card.classList.toggle('solved', this.solvedFloors.has(n));
    });
  }

  private loop(): void {
    requestAnimationFrame(() => this.loop());

    const now = performance.now();
    const dt = Math.min(0.05, (now - this.lastFrameTime) / 1000);
    this.lastFrameTime = now;
    this.elapsed += dt;

    const maatRatio = this.solvedFloors.size / 10;

    // Elevador acompanha o jogador durante a viagem
    if (this.player.isRidingElevator) {
      this.elevatorY = this.player.position.y;
      const approx = FLOORS_META.reduce((best, fm) =>
        Math.abs(fm.footprint.y - this.elevatorY) < Math.abs(best.footprint.y - this.elevatorY) ? fm : best
      );
      this.elevatorFloor = approx.number;
      this.elElevPos.textContent = `ELV ${String(this.elevatorFloor).padStart(2, '0')}`;
    }

    // Transição suave do corte frontal
    const targetCutaway = this.cutawayEnabled ? 1 : 0;
    this.cutawayProgress = THREE.MathUtils.lerp(this.cutawayProgress, targetCutaway, Math.min(1, dt * 6));

    // Atualiza jogador
    const currentFloorObj = this.floors[this.player.currentFloor - 1];
    const canMove = this.mode === 'explore' && this.elHelpModal.classList.contains('hidden');

    // Rotação de câmera por teclas Q / R no modo exploração ou Q / E no modo maquete
    if (this.mode === 'explore') {
      if (this.keys.has('KeyQ')) this.camYaw += dt * 1.9;
      if (this.keys.has('KeyR')) this.camYaw -= dt * 1.9;
    } else if (this.mode === 'diorama') {
      if (this.keys.has('KeyQ') || this.keys.has('ArrowLeft') || this.keys.has('KeyA')) this.dioramaAngle -= dt * 1.1;
      if (this.keys.has('KeyE') || this.keys.has('ArrowRight') || this.keys.has('KeyD')) this.dioramaAngle += dt * 1.1;
      if (this.keys.has('KeyW') || this.keys.has('ArrowUp')) {
        this.dioramaTargetY = Math.min(TOTAL_BUILDING_HEIGHT - 2, this.dioramaTargetY + dt * 18);
      }
      if (this.keys.has('KeyS') || this.keys.has('ArrowDown')) {
        this.dioramaTargetY = Math.max(2, this.dioramaTargetY - dt * 18);
      }
    }

    this.player.update(dt, this.elapsed, this.keys, this.camYaw, currentFloorObj, canMove, this.audio);

    // Coleta automática da Pena de Maat do pavimento
    if (!currentFloorObj.relicCollected && currentFloorObj.relicMesh && this.mode === 'explore') {
      const worldRelic = currentFloorObj.relicPos
        .clone()
        .add(new THREE.Vector3(0, currentFloorObj.meta.footprint.y, 0));
      const distRelic = Math.hypot(
        this.player.position.x - worldRelic.x,
        this.player.position.z - worldRelic.z
      );
      if (distRelic < 1.75) {
        currentFloorObj.relicCollected = true;
        currentFloorObj.relicMesh.visible = false;
        this.relicsCollected++;
        this.audio.playRelicPickup();
        this.showToast(`Pena de Maat coletada no Andar ${currentFloorObj.meta.code}! (${this.relicsCollected}/10)`, 'gold');
        this.updateHUD();
      }
    }

    // Procura mecanismo interativo mais próximo no andar atual
    this.activeInteractable = null;
    if (this.mode === 'explore' && !this.player.isRidingElevator) {
      let bestDist = Infinity;
      for (const it of currentFloorObj.interactables) {
        if (it.isAvailable && !it.isAvailable()) continue;
        const d = Math.hypot(this.player.position.x - it.position.x, this.player.position.z - it.position.z);
        if (d < it.radius && d < bestDist) {
          bestDist = d;
          this.activeInteractable = it;
        }
      }
    }

    if (this.activeInteractable) {
      this.elPrompt.classList.remove('hidden');
      this.elPromptText.textContent = this.activeInteractable.getLabel();
    } else {
      this.elPrompt.classList.add('hidden');
    }

    // Atualiza 2 luzes dinâmicas eficientes no pavimento ativo
    const activeMeta = currentFloorObj.meta;
    const ly = activeMeta.footprint.y + activeMeta.footprint.height - 1.1;
    this.floorLightA.position.set(activeMeta.footprint.offsetX - 5.2, ly, activeMeta.footprint.offsetZ + 2.6);
    this.floorLightB.position.set(activeMeta.footprint.offsetX + 5.2, ly, activeMeta.footprint.offsetZ + 2.6);
    this.floorLightA.color.setHex(activeMeta.footprint.ambientHex);
    this.floorLightB.color.setHex(activeMeta.footprint.ambientHex);

    // Atualiza entorno, estrutura central e todos os 10 andares
    this.env.update(dt, this.elapsed, maatRatio, this.solvedFloors.has(10));
    this.core.updateCore(
      dt,
      this.elapsed,
      maatRatio,
      this.elevatorY,
      this.cutawayProgress,
      this.player.currentFloor,
      this.mode === 'explore'
    );

    for (const fl of this.floors) {
      fl.update(dt, this.elapsed, maatRatio);
    }

    // Atualiza texto dinâmico de progresso
    if (this.mode !== 'title') {
      this.elProgressDetail.textContent = currentFloorObj.getProgressText();
    }

    // Posiciona câmera conforme modo ativo
    this.updateCamera(dt, maatRatio);

    this.renderer.render(this.scene, this.camera);
  }

  private updateCamera(dt: number, maatRatio: number): void {
    const snap = this.snapCameraNextFrame;
    this.snapCameraNextFrame = false;
    const damp = snap ? 1 : Math.min(1, dt * 8.5);

    if (this.mode === 'title') {
      const a = 0.44 + Math.sin(this.elapsed * 0.15) * 0.36;
      const dist = 78;
      this.camera.position.set(Math.sin(a) * dist, 33 + Math.sin(this.elapsed * 0.25) * 3, Math.cos(a) * dist);
      this.camera.lookAt(0, 27.5, 0);
      return;
    }

    if (this.mode === 'diorama') {
      const horiz = Math.cos(this.dioramaPitch) * this.dioramaDist;
      const vert = Math.sin(this.dioramaPitch) * this.dioramaDist;
      const desiredPos = new THREE.Vector3(
        Math.sin(this.dioramaAngle) * horiz,
        Math.max(4, this.dioramaTargetY + vert),
        Math.cos(this.dioramaAngle) * horiz
      );
      this.camera.position.lerp(desiredPos, damp);
      this.camera.lookAt(0, this.dioramaTargetY, 0);
      return;
    }

    // Modo Exploração (1ª ou 3ª Pessoa)
    const p = this.player.position;
    // Leve tremor arquitetônico quando Isfet é muito alto (acalmando conforme Maat sobe)
    const tremor = maatRatio < 0.2 ? Math.sin(this.elapsed * 19) * 0.012 * (1 - maatRatio * 5) : 0;

    if (this.isFirstPerson && !this.player.isRidingElevator) {
      const eye = new THREE.Vector3(p.x, p.y + 1.72 + tremor, p.z);
      this.camera.position.lerp(eye, snap ? 1 : Math.min(1, dt * 18));
      const look = new THREE.Vector3(
        eye.x - Math.sin(this.camYaw) * Math.cos(this.camPitch) * 10,
        eye.y - Math.sin(this.camPitch) * 10,
        eye.z - Math.cos(this.camYaw) * Math.cos(this.camPitch) * 10
      );
      this.camera.lookAt(look);
    } else {
      const dist = this.player.isRidingElevator ? 11.5 : this.camDist;
      const horiz = Math.cos(this.camPitch) * dist;
      const vert = Math.sin(this.camPitch) * dist + 1.75;
      const desired = new THREE.Vector3(
        p.x + Math.sin(this.camYaw) * horiz,
        p.y + vert + tremor,
        p.z + Math.cos(this.camYaw) * horiz
      );
      // Garante que a câmera jamais ultrapasse a laje de teto do andar atual
      const meta = FLOORS_META[this.player.currentFloor - 1];
      if (!this.player.isRidingElevator && meta.number < 10) {
        const ceilingLimit = meta.footprint.y + meta.footprint.height - 1.25;
        desired.y = Math.min(desired.y, ceilingLimit);
      }
      this.camera.position.lerp(desired, snap ? 1 : Math.min(1, dt * 10));
      const lookX = p.x - Math.sin(this.camYaw) * 2.2;
      const lookZ = p.z - Math.cos(this.camYaw) * 2.2;
      this.camera.lookAt(lookX, p.y + 1.45, lookZ);
    }
  }
}
