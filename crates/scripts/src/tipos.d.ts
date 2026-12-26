// Gerado pela Evengia a partir de proto/evengia/v1. Não edite: é refeito ao abrir o projeto.

declare type Valor = boolean | number | string | { x: number; y: number; z: number } | Valor[] | null;

declare interface Evento {
  type: string;
  step: number;
  time_s: number;
  source: string;
  target: string;
  data: Record<string, Valor>;
}

declare interface Contexto {
  /** Nome do script. */
  readonly name: string;
  /** Passo da simulação. */
  step: number;
  /** Tempo simulado, s. */
  time: number;
  /** Tempo simulado perdido, s: a soma do `dt` dos `onTick` interrompidos pelo tempo máximo desde o último que chegou ao fim. */
  lostTime: number;
  vars: {
    get<T extends Valor>(nome: string, padrao: T): T;
    set(nome: string, valor: Valor): void;
  };
  log: { info(texto: unknown): void; warn(texto: unknown): void; error(texto: unknown): void };
}

/** O que cada arquivo de scripts/ exporta por padrão. Arquivo sem isso é só módulo dos outros. */
declare interface Script {
  /** Ordem de execução (menor primeiro; empate pelo nome). */
  order?: number;
  /** "critical" = roda em todo passo, sem esperar o orçamento de tempo dos scripts. */
  priority?: "normal" | "critical";
  /** De quantos em quantos passos o onTick roda (padrão 1). O dt traz o tempo de todos eles. Não vale para "critical". */
  every?: number;
  onStart?(ctx: Contexto): void;
  onTick?(ctx: Contexto, dt: number): void;
  onEvent?(ctx: Contexto, e: Evento): void;
  onStop?(ctx: Contexto): void;
}
