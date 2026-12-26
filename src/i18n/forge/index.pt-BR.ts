export default {
  none: "Nenhuma conta de Git", noneBody: "Acompanhe revisões, pull requests e pipelines sem entrar de novo no site. Basta um token de acesso, e o formulário mostra como conseguir.",
  navCount: "Git: {n} esperando você", refresh: "Atualizar", openInBrowser: "Abrir no navegador",
  view: { inbox: "Início", pulls: "Pull requests", accounts: "Contas" },
  account: {
    add: "Adicionar conta", edit: "Editar {name}", all: "Todas as contas", label: "Conta", service: "Serviço", url: "Endereço", urlHint: "O mesmo que você abre no navegador.",
    token: "Token de acesso", network: "Rede e certificado", routeHint: "Para um servidor que só responde dentro de uma rede.", newToken: "Novo token",
    deleteOf: "Excluir {name}", deleteTitle: "Excluir {name}?", deleteBody: "O token sai do Hostdeck, mas continua valendo até você revogá-lo no site.",
    missing: "Conta não encontrada", missingBody: "Ela foi excluída ou ainda não foi sincronizada com este computador.", missingScope: "Comentar, aprovar e fazer merge: o token precisa do escopo {scope}.",
  },
  health: {
    ok: "Conectada", waiting: "Conectando", offline: "Sem conexão", refused: "Token recusado", failed: "Falhou",
    offlineHint: "O servidor não responde. Se ele precisa de VPN, ligue-a: a conta volta sozinha.", refusedHint: "Ele venceu, foi revogado ou não foi copiado inteiro.", asOf: "Mostrando o que foi carregado {when}.",
  },
  tutorial: {
    gitlab: {
      open: "Abra a página do token e entre como sempre, com o segundo fator.", name: "Crie um token pessoal com o nome Hostdeck.", expiry: "Escolha a data de validade mais distante permitida.",
      scope: "Marque o escopo api. Com read_api dá para ler, mas não comentar, aprovar nem fazer merge.", copy: "Crie, copie na hora, porque o site não mostra de novo, e cole acima.", test: "Clique em Testar.",
    },
    problem: {
      refused: { when: "O token é recusado", then: "Confira se foi copiado inteiro, se não venceu e se não foi revogado." },
      scope: { when: "Algo não é permitido", then: "Crie outro token com o escopo api." },
      disabled: { when: "A página não deixa criar um token", then: "A empresa pode ter desativado. Fale com quem administra o servidor." },
      silent: { when: "O servidor não responde", then: "Confira o endereço e a VPN, ou passe por um host SSH em Rede e certificado." },
    },
  },
  inbox: { clear: "Nada precisa de você agora", clearBody: "Revisões, problemas e menções aparecem aqui.", noMentions: "Não foi possível ler as menções de {name}. O resto está completo." },
  group: {
    review: "Esperando sua revisão", reviewBody: "Você ainda não revisou, ou houve commits depois da sua revisão.", problem: "Suas, com problema", problemBody: "A pipeline falhou, há conflitos ou pediram mudanças.",
    reply: "Suas, esperando sua resposta", replyBody: "A última mensagem de uma conversa aberta é de outra pessoa.", ready: "Suas, prontas para merge", readyBody: "Aprovadas, sem conflitos e sem nada falhando.",
    mentions: "Menções e issues", mentionsBody: "Saem da lista quando marcadas como concluídas no site.",
  },
  role: { label: "Relação comigo", author: "Criadas por mim", reviewer: "Para eu revisar", assignee: "Atribuídas a mim", any: "Todas" },
  state: { label: "Estado", open: "Abertas", merged: "Com merge", closed: "Fechadas" },
  pull: { draft: "Rascunho", conflicts: "Conflitos", comments: "Comentários", search: "Buscar pelo título", project: "grupo/projeto", none: "Nada encontrado", noneBody: "Tente outro filtro.", more: "Mostrar mais" },
  run: { pending: "Esperando", running: "Rodando", success: "Passou", failed: "Falhou", canceled: "Cancelada", skipped: "Pulada", manual: "Manual" },
  review: { pending: "não revisou", commented: "comentou", approved: "aprovou", changesRequested: "pediu mudanças" },
  detail: {
    parts: "Partes", talk: "Conversa", pipeline: "Pipeline", history: "Mostrar atividade", noBody: "Sem descrição.", approvalsLeft: "Falta {n} aprovação | Faltam {n} aprovações", approved: "Aprovada",
    mergeable: "Pronta para merge", blocked: "Ainda não pode receber merge: {why}",
  },
  blocker: {
    draft: "é um rascunho", conflicts: "há conflitos", pipelineRunning: "a pipeline está rodando", pipelineFailed: "a pipeline precisa passar", approvals: "faltam aprovações", changesRequested: "pediram mudanças",
    openThreads: "há conversas abertas", needsRebase: "precisa de rebase", notOpen: "não está aberta", checking: "o servidor ainda está verificando", other: "uma regra do projeto",
  },
  thread: { general: "Conversa", open: "Aberta", resolved: "Resolvida", edited: "editado" },
  pipeline: {
    jobs: "Jobs", pick: "Escolha um job para ver o log.", child: "outra pipeline", back: "Voltar à pipeline anterior", stale: "Não foi possível atualizar", truncated: "Só o fim do log é mostrado.", log: "Log de {name}", noLog: "Ainda não há log.",
  },
};
