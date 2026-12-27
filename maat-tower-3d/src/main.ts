import { MaatTowerGame } from './game';

const canvas = document.getElementById('game-canvas') as HTMLCanvasElement | null;
if (!canvas) {
  throw new Error('Canvas #game-canvas não encontrado.');
}

new MaatTowerGame(canvas);
