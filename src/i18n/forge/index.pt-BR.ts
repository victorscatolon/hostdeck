export default {
  none: "Nenhuma conta de Git", noneBody: "Acompanhe revisões, pull requests e pipelines sem entrar de novo no site. Basta um token de acesso, e o formulário mostra como conseguir.",
  navCount: "Git: {n} esperando você", refresh: "Atualizar", openInBrowser: "Abrir no navegador",
  view: { inbox: "Início", pulls: "Pull requests", issues: "Issues", projects: "Projetos", accounts: "Contas" },
  account: {
    add: "Adicionar conta", edit: "Editar {name}", all: "Todas as contas", label: "Conta", service: "Serviço", url: "Endereço", urlHint: "O mesmo que você abre no navegador.",
    token: "Token de acesso", network: "Rede e certificado", routeHint: "Para um servidor que só responde dentro de uma rede.", newToken: "Novo token",
    deleteOf: "Excluir {name}", deleteTitle: "Excluir {name}?", deleteBody: "O token sai do Hostdeck, mas continua valendo até você revogá-lo no site.",
    missing: "Conta não encontrada", missingBody: "Ela foi excluída ou ainda não foi sincronizada com este computador.", missingScope: "Comentar, aprovar e fazer merge: o token precisa do escopo {scope}.", missingOrg: "Ver equipes e organizações: o token precisa do escopo {scope}.", missingMentions: "Ver menções: o token precisa do escopo {scope}.",
  },
  notice: { review: "Pediram sua revisão", pipelineFailed: "A pipeline falhou", pipelinePassed: "A pipeline passou", comment: "Novo comentário", mention: "Mencionaram você", issue: "Uma issue para você", many: "{n} novidades no Git" },
  notify: { title: "Avisos", reviews: "Pedem minha revisão", pipelines: "Termina a pipeline de um pull request meu", comments: "Comentários nos meus pull requests e menções", hint: "Só com o Hostdeck aberto e desbloqueado. Podem levar até 3 minutos." },
  renew: {
    open: "Renovar", of: "Token de {name}", title: "Renovar o token de {name}", until: "Válido até", hint: "Muitos servidores aceitam no máximo um ano.", go: "Renovar token", body: "O servidor cria um token novo e revoga o atual. O Hostdeck guarda o novo, sem precisar abrir o site.",
    alone: "Os outros computadores vão precisar do token novo", aloneBody: "A sincronização das senhas está desligada. Depois de renovar, a conta para de funcionar neles até você digitar um token novo lá.", done: "Token renovado.", notSynced: "Token renovado, mas só neste computador", notSyncedBody: "Os outros recebem quando a sincronização voltar a funcionar.",
    unsure: "Pode ter sido renovado. Se a conta mostrar token recusado, crie outro no site.", lostTitle: "Não foi possível salvar o token novo", lost: "O token foi trocado, mas não pôde ser salvo. Crie outro no site e digite-o na conta.",
  },
  health: {
    ok: "Conectada", waiting: "Conectando", offline: "Sem conexão", refused: "Token recusado", failed: "Falhou",
    offlineHint: "O servidor não responde. Se ele precisa de VPN, ligue-a: a conta volta sozinha.", refusedHint: "Ele venceu, foi revogado ou não foi copiado inteiro.", asOf: "Mostrando o que foi carregado {when}.",
  },
  tutorial: {
    gitlab: {
      open: "Abra a página do token e entre como sempre, com o segundo fator.", name: "Crie um token pessoal com o nome Hostdeck.", expiry: "Escolha a data de validade mais distante permitida.",
      scope: "Marque o escopo api. Com read_api dá para ler, mas não comentar, aprovar nem fazer merge.", copy: "Crie, copie na hora, porque o site não mostra de novo, e cole acima.", test: "Clique em \"{button}\".",
    },
    classic: {
      label: "Token clássico", open: "Abra a página do token e entre como sempre, com o segundo fator. O nome e os escopos já vêm preenchidos.", expiry: "Escolha por quanto tempo ele vale.",
      scope: "Confira se repo e read:org estão marcados.", copy: "Gere, copie na hora, porque o site não mostra de novo, e cole acima.",
      sso: "Se a organização usa SSO: na lista de tokens, clique em Configure SSO e autorize a organização.", test: "Clique em \"{button}\".",
    },
    granular: {
      label: "Token granular", open: "Para organizações que bloqueiam o clássico. Abra a página do token e entre como sempre.", owner: "Em Resource owner, escolha a organização. O token só serve para uma.",
      repos: "Escolha os repositórios.", permissions: "Confira as permissões: leitura e escrita em Contents, Pull requests, Issues e Actions, e leitura em Commit statuses.", copy: "Gere, copie na hora e cole acima.",
      approval: "Se a organização precisa aprovar, nada dela aparece até um administrador aprovar.", test: "Clique em \"{button}\".",
    },
    gitea: {
      open: "Abra a página de aplicativos e entre como sempre, com o segundo fator. No Forgejo é igual.", name: "Na parte dos tokens, digite Hostdeck como nome de um novo.",
      scope: "Abra as permissões. Escolha leitura e escrita em repository e issue, e leitura em user, notification e organization.", access: "Se ele perguntar quais repositórios, escolha todos, e não só os públicos.",
      copy: "Gere, copie na hora, porque o site não mostra de novo, e cole acima. Ele não vence.", test: "Clique em \"{button}\".",
    },
    problem: {
      sso: { when: "Uma organização não aparece ou nega acesso", then: "Autorize o token no SSO da organização ou peça a aprovação a um administrador." },
      refused: { when: "O token é recusado", then: "Confira se foi copiado inteiro, se não venceu e se não foi revogado." },
      scope: { when: "Algo não é permitido", then: "Crie outro token com o escopo {scope}." },
      disabled: { when: "A página não deixa criar um token", then: "A empresa pode ter desativado. Fale com quem administra o servidor." },
      silent: { when: "O servidor não responde", then: "Confira o endereço e a VPN, ou passe por um host SSH em Rede e certificado." },
    },
  },
  inbox: { clear: "Nada precisa de você agora", clearBody: "Revisões, problemas e menções aparecem aqui.", noMentions: "Não foi possível ler as menções de {name}. O resto está completo." },
  group: {
    review: "Esperando sua revisão", reviewBody: "Você ainda não revisou, ou houve commits depois da sua revisão.", problem: "Seus, com problema", problemBody: "A pipeline falhou, há conflitos ou pediram mudanças.",
    reply: "Seus, esperando sua resposta", replyBody: "A última mensagem de uma conversa aberta é de outra pessoa.", ready: "Seus, prontos para merge", readyBody: "Aprovados, sem conflitos e sem nada falhando.",
    mentions: "Menções e issues", mentionsBody: "Saem da lista quando marcadas como concluídas no site.",
  },
  role: { label: "Relação comigo", author: "Criados por mim", reviewer: "Para eu revisar", assignee: "Atribuídos a mim", any: "Todos" },
  state: { label: "Estado", open: "Abertos", merged: "Com merge", closed: "Fechados" },
  is: { open: "Aberto", merged: "Com merge", closed: "Fechado" },
  pull: { draft: "Rascunho", conflicts: "Conflitos", comments: "Comentários", search: "Buscar pelo título", project: "grupo/projeto", none: "Nada encontrado", noneBody: "Tente outro filtro.", more: "Mostrar mais" },
  run: { pending: "Esperando", running: "Rodando", success: "Passou", failed: "Falhou", canceled: "Cancelada", skipped: "Pulada", manual: "Manual" },
  review: { pending: "não revisou", commented: "comentou", approved: "aprovou", changesRequested: "pediu mudanças" },
  detail: {
    parts: "Partes", talk: "Conversa", changes: "Alterações", pipeline: "Pipeline", history: "Mostrar atividade", noBody: "Sem descrição.", discard: "Descartar o texto que você não enviou?", discardConfirm: "Descartar", approvalsLeft: "Falta {n} aprovação | Faltam {n} aprovações", approved: "Aprovado",
    mergeable: "Pronto para merge", blocked: "Ainda não pode receber merge: {why}",
  },
  blocker: {
    draft: "é um rascunho", conflicts: "há conflitos", pipelineRunning: "a pipeline está rodando", pipelineFailed: "a pipeline precisa passar", approvals: "faltam aprovações", changesRequested: "pediram mudanças",
    openThreads: "há conversas abertas", needsRebase: "precisa de rebase", notOpen: "não está aberto", checking: "o servidor ainda está verificando", other: "uma regra do projeto",
  },
  thread: {
    general: "Conversa", open: "Aberta", resolved: "Resolvida", edited: "editado", replyTo: "Escreva uma resposta", reply: "Responder", resolve: "Resolver", reopen: "Reabrir conversa", newComment: "Escreva um comentário", comment: "Comentar",
    markdown: "Aceita Markdown. Ctrl+Enter envia.",
  },
  act: {
    approve: "Aprovar", unapprove: "Retirar minha aprovação", requestChanges: "Pedir mudanças", changesTitle: "Pedir mudanças", changesLabel: "O que precisa mudar", merge: "Fazer merge", mergeLater: "Merge quando estiver pronto", scheduled: "O merge será feito quando tudo estiver pronto.", cancelAutoMerge: "Cancelar merge automático",
    draft: "Marcar como rascunho", ready: "Marcar como pronto", close: "Fechar sem merge", closeTitle: "Fechar {number} sem merge?", closeBody: "Dá para reabrir depois.", reopen: "Reabrir", more: "Mais ações",
    password: "Confirme a aprovação", passwordLabel: "Senha do site", passwordHint: "Este projeto pede a senha a cada aprovação. O Hostdeck não a guarda. Se a sua empresa entra com SAML, aprove no navegador.",
  },
  merge: {
    title: "Merge de {number}", into: "Para", approvals: "Aprovações", noApprovals: "Nenhuma", noPipeline: "Nenhuma", later: "Ainda falta: {why}. O serviço fará o merge sozinho quando isso for resolvido.", wait: "Esperar a pipeline passar",
    squash: "Juntar os commits em um só (squash)", squashAlways: "Juntar os commits em um só (squash), como o projeto exige", removeBranch: "Apagar a branch {branch}", now: "Fazer merge agora", schedule: "Merge quando estiver pronto",
  },
  failed: {
    changed: { title: "Mudou enquanto isso", action: "Nada foi feito. A tela já mostra a versão nova: olhe antes de tentar de novo." },
    unsure: { title: "O servidor não confirmou", action: "Pode ter sido feito. A página foi lida de novo: confira antes de repetir." },
    unsureNew: { title: "O servidor não confirmou", action: "Pode ter sido criado. Procure na lista antes de tentar de novo." },
    denied: { title: "Você não pode fazer isso", action: "O projeto não permite ou falta permissão ao token. Se uma senha foi pedida, confira." },
    rejected: { title: "O serviço não aceitou", action: "Nada foi feito. O motivo está abaixo." },
  },
  issueRole: { assignee: "Atribuídas a mim", author: "Criadas por mim", any: "Todas" },
  issueState: { open: "Abertas", closed: "Fechadas" },
  issue: { open: "Aberta", closed: "Fechada", close: "Fechar issue", reopen: "Reabrir issue", assignees: "Responsáveis", nobody: "Ninguém", labels: "Etiquetas", noLabels: "Nenhuma" },
  project: {
    search: "Buscar projetos", none: "Nenhum projeto com esse nome entre os que você segue ou participa.", starred: "Com estrela", back: "Voltar aos projetos", parts: "Partes do projeto", pulls: "Pull requests", issues: "Issues", pipelines: "Pipelines", branches: "Branches",
    allPipelines: "Todas as pipelines", noPipelines: "Este projeto ainda não rodou nenhuma pipeline.",
  },
  branch: { search: "Buscar branches", mine: "Só as minhas", hasPull: "Tem pull request", newPullOf: "Novo pull request de {name}" },
  newPull: {
    open: "Novo pull request", title: "Novo pull request", project: "Projeto", source: "Da branch", target: "Para a branch", same: "Escolha outra branch.", name: "Título", body: "Descrição", markdown: "Aceita Markdown.", reviewers: "Revisores",
    draft: "Criar como rascunho", removeBranch: "Apagar a branch depois do merge", create: "Criar pull request", reviewersMissing: "O pull request foi criado, mas nem todos os revisores puderam ser incluídos.",
  },
  newIssue: { open: "Nova issue", title: "Nova issue", create: "Criar issue" },
  diff: {
    files: "Arquivos alterados", progress: "{done} de {total} vistos", viewed: "Visto", none: "Nenhuma alteração.", empty: "Só o nome mudou.", noPatch: "Não é texto ou é grande demais para o serviço enviar. Abra no navegador.",
    added: "Novo", removed: "Excluído", renamed: "Renomeado", commentNew: "Comentar na linha {line}", commentOld: "Comentar na linha removida {line}", lost: "Você escrevia sobre linhas que mudaram. Estes comentários não foram enviados.", copied: "Comentário copiado.", newCommits: "Há commits novos.", loose: "Sobre linhas que não estão mais nas alterações:",
    truncated: "Há mais arquivos. Veja o resto no navegador.",
  },
  pipeline: {
    jobs: "Jobs", pick: "Escolha um job para ver o log.", child: "outra pipeline", back: "Voltar à pipeline anterior", stale: "Não foi possível atualizar", truncated: "Só o fim do log é mostrado.", retry: "Rodar de novo", start: "Iniciar", cancel: "Cancelar job", startTitle: "Iniciar {name}?", startBody: "Jobs manuais costumam publicar em um ambiente.", retryTitle: "Rodar {name} de novo?", retryBody: "Ele já passou. Se publica em um ambiente, publica outra vez.", cancelTitle: "Cancelar {name}?", cancelBody: "Se ele publica em um ambiente, pode ficar pela metade.", log: "Log de {name}", noLog: "Ainda não há log.",
  },
};
