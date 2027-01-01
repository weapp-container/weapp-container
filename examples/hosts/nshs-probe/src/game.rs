pub(super) const BOARD: &str =
    include_str!("../../../apps/xing-tang-xiao/src/games/match/board.ts");
pub(super) const PLAY: &str = r#"
    import { Board, mulberry32 } from './board';
    export function play(seed: number): string {
        const board = new Board(mulberry32(seed), 6);
        board.fillFresh();
        const hint = board.findHint();
        if (!hint) throw new Error('no opening move');
        const from = hint[0], to = hint[1];
        const swap = board.trySwap(from.r, from.c, to.r, to.c);
        if (!swap.ok) throw new Error('hint was rejected');
        const steps = board.settle(swap.seed, to);
        return JSON.stringify({ from, to, scores: steps.map(step => step.score), matched: board.hasMatch() });
    }
"#;
