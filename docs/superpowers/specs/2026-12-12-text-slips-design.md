# Item 15: text slips. DRAFT design + plan sketch (design lane, 2026-12-12)

STATUS: APPROVED by the PO 2026-12-15 (option 1, as written). Branch fix/refbox/text-slips.
AMENDED by the PO 2026-12-16: design item 3 is DROPPED (the "penalty list too long" message is removed, not
translated), and `mode-switch-out-of-beep-test` from item 4 is DROPPED (leaving Beep Test has no message page, so it
could never be shown). Their English text and draft translations below are history only.

PO rulings so far: KEEP item 15 (12-12). For (d), PO picked option 1: two direction-specific sentences.

## Verified on origin/master (12-12)
a. `portal-enabled = When { $portal }PORTAL is enabled…`: the space is missing in ALL 15 ftl files (confirmation.rs:31).
b. `check-version = Check Version`: mixed case beside CANCEL/APPLY (configuration.rs:624). 11 Latin-script languages
   use capitals for APPLY; ja/ko/th/zh have no case.
c. penalty_editor.rs:391 `ListTooLong(format!("{too_long:?}"))` -> app/mod.rs:5607 builds an English-only string with
   the Debug struct. Penalties only (MAX_LIST_LEN 8; warnings and fouls are usize::MAX). Reached when one team has
   more than 8 active penalties.
d. portal_name_for_mode(BeepTest) = "". crosses_portal(Hockey|Rugby <-> BeepTest) raises PortalTenantSwitch
   (app/mod.rs:3625), and confirmation.rs:51 then renders "…re-connect to  Portal" (or "link to  Portal").
   The Custom-source branch (mode-switch-custom-site) has no blank and stays unchanged.
"preceeding" is already fixed. The Fouls and Warnings title goes to the live-updates lane (not here).

## Design (as put to the PO)
1. Space: "{ $portal }PORTAL" -> "{ $portal } PORTAL" in all 15 (ja: "{ $portal }Portal" -> "{ $portal } Portal").
2. CHECK VERSION, upper-case in en, de, es, fr, id, it, ms, nl, pt, tl, tr:
   VERSION PRÜFEN · COMPROBAR VERSIÓN · VÉRIFIER LA VERSION · PERIKSA VERSI · CONTROLLA VERSIONE · SEMAK VERSI ·
   VERSIE CONTROLEREN · VERIFICAR VERSÃO · TINGNAN ANG BERSYON · SÜRÜMÜ DENETLE. ja/ko/th/zh are unchanged.
3. New key `penalty-list-too-long`, `$team` select [dark] / [light] / *[both]. ListTooLong carries which team(s)
   (no Debug string); app/mod.rs uses fl!. The generic "An error occurred…" branch is NOT in scope.
4. New keys `mode-switch-into-beep-test` and `mode-switch-out-of-beep-test` (arg `$portal`). confirmation.rs picks
   them when to_mode or from_mode is BeepTest; otherwise mode-switch-portal-tenant as today.
Tests: one per fix that FAILS on master (e.g. the rendered text for each kind has no "  Portal" and no "{" / "black:").
Branch: fix/refbox/text-slips, a fresh worktree from origin/master. Not for v0.5.8. Lean process (refbox UI text).
Multi-site surfaces: 15 ftl files, confirmation.rs, penalty_editor.rs, app/mod.rs (the PenaltyOverviewComplete arm).

## English text (PO-approved wording in the option-1 message)
penalty-list-too-long = { $team ->
    [dark] The { -dark-team-name } penalty list is too long.
    [light] The { -light-team-name } penalty list is too long.
   *[both] The { -dark-team-name } and { -light-team-name } penalty lists are too long.
} Some penalties will not be visible on the main page.
mode-switch-into-beep-test = Changing the app mode will disable the link to { $portal } Portal.
mode-switch-out-of-beep-test = Changing the app mode needs a restart. You must then connect to { $portal } Portal.

## Draft translations (machine-written; add to item 30's translator round)
Pattern per language: penalty one-team / both-teams / trailing sentence; into; out.
de: Die Strafenliste von { -dark-team-name } ist zu lang. / Die Strafenlisten von { -dark-team-name } und { -light-team-name } sind zu lang. / Einige Strafen sind auf der Hauptseite nicht sichtbar. | Wenn Sie den App-Modus wechseln, wird die Verbindung zu { $portal } Portal getrennt. | Das Wechseln des App-Modus erfordert einen Neustart. Danach müssen Sie sich mit { $portal } Portal verbinden.
es: La lista de penalizaciones de { -dark-team-name } es demasiado larga. / Las listas de penalizaciones de … y … son demasiado largas. / Algunas penalizaciones no se verán en la página principal. | Cambiar el modo de la aplicación desactivará el enlace a { $portal } Portal. | Cambiar el modo de la aplicación requiere reiniciar. Después deberás conectarte a { $portal } Portal.
fr: La liste des pénalités de { -dark-team-name } est trop longue. / Les listes des pénalités de … et … sont trop longues. / Certaines pénalités ne seront pas visibles sur la page principale. | Changer le mode de l'application désactivera le lien vers { $portal } Portal. | Changer le mode de l'application nécessite un redémarrage. Vous devrez ensuite vous connecter à { $portal } Portal.
id: Daftar penalti { -dark-team-name } terlalu panjang. / Daftar penalti … dan … terlalu panjang. / Beberapa penalti tidak akan terlihat di halaman utama. | Mengubah mode aplikasi akan menonaktifkan tautan ke { $portal } Portal. | Mengubah mode aplikasi memerlukan mulai ulang. Setelah itu Anda harus menghubungkan ke { $portal } Portal.
it: L'elenco delle penalità di { -dark-team-name } è troppo lungo. / Gli elenchi delle penalità di … e … sono troppo lunghi. / Alcune penalità non saranno visibili nella pagina principale. | Cambiare la modalità dell'app disabiliterà il collegamento a { $portal } Portal. | Cambiare la modalità dell'app richiede un riavvio. Poi sarà necessario collegarsi a { $portal } Portal.
ja: { -dark-team-name }のペナルティリストが長すぎます。/ { -dark-team-name }と{ -light-team-name }のペナルティリストが長すぎます。/ 一部のペナルティはメインページに表示されません。| アプリのモードを変更すると、{ $portal } Portalへのリンクが無効になります。| アプリのモードを変更するには再起動が必要です。その後、{ $portal } Portalに接続する必要があります。
ko: { -dark-team-name } 페널티 목록이 너무 깁니다. / { -dark-team-name } 및 { -light-team-name } 페널티 목록이 너무 깁니다. / 일부 페널티는 메인 페이지에 표시되지 않습니다. | 앱 모드를 변경하면 { $portal } Portal 연결이 끊어집니다. | 앱 모드를 변경하려면 재시작이 필요합니다. 그런 다음 { $portal } Portal에 연결해야 합니다.
ms: Senarai penalti { -dark-team-name } terlalu panjang. / Senarai penalti … dan … terlalu panjang. / Sesetengah penalti tidak akan kelihatan di halaman utama. | Menukar mod aplikasi akan menyahaktifkan pautan ke { $portal } Portal. | Menukar mod aplikasi memerlukan mula semula. Selepas itu anda perlu menyambung ke { $portal } Portal.
nl: De straflijst van { -dark-team-name } is te lang. / De straflijsten van … en … zijn te lang. / Sommige straffen zijn niet zichtbaar op de hoofdpagina. | Het wijzigen van de app-modus verbreekt de verbinding met { $portal } Portal. | Het wijzigen van de app-modus vereist opnieuw opstarten. Daarna moet u verbinding maken met { $portal } Portal.
pt: A lista de penalidades da equipa { -dark-team-name } é demasiado longa. / As listas de penalidades das equipas … e … são demasiado longas. / Algumas penalidades não serão visíveis na página principal. | Alterar o modo da aplicação desativará a ligação ao { $portal } Portal. | Alterar o modo da aplicação exige reiniciar. Depois terá de se ligar ao { $portal } Portal.
th: รายการโทษของ{ -dark-team-name }ยาวเกินไป / รายการโทษของ{ -dark-team-name }และ{ -light-team-name }ยาวเกินไป / โทษบางรายการจะไม่แสดงในหน้าหลัก | การเปลี่ยนโหมดแอปจะปิดใช้งานการเชื่อมต่อกับ { $portal } Portal | การเปลี่ยนโหมดแอปต้องเริ่มโปรแกรมใหม่ จากนั้นคุณต้องเชื่อมต่อกับ { $portal } Portal
tl: Masyadong mahaba ang listahan ng penalty ng { -dark-team-name }. / Masyadong mahaba ang mga listahan ng penalty ng … at …. / May mga penalty na hindi makikita sa pangunahing pahina. | Ang pagbabago ng mode ng app ay magpapatay ng koneksyon sa { $portal } Portal. | Ang pagbabago ng mode ng app ay nangangailangan ng restart. Pagkatapos, kailangan mong kumonekta sa { $portal } Portal.
tr: { -dark-team-name } ceza listesi çok uzun. / { -dark-team-name } ve { -light-team-name } ceza listeleri çok uzun. / Bazı cezalar ana sayfada görünmeyecek. | Uygulama modunu değiştirmek { $portal } Portal bağlantısını devre dışı bırakacaktır. | Uygulama modunu değiştirmek yeniden başlatma gerektirir. Ardından { $portal } Portal'a bağlanmanız gerekecektir.
zh: { -dark-team-name }的罚则列表过长。/ { -dark-team-name }和{ -light-team-name }的罚则列表过长。/ 部分罚则将不会显示在主页面上。| 更改应用模式将断开与 { $portal } Portal 的连接。| 更改应用模式需要重启。之后您需要连接到 { $portal } Portal。
Before use: check each language's existing word for "penalty" in its ftl (e.g. black-penalties) and match it. nl: use "straflijst".

## Plan sketch (for writing-plans after approval)
T1 ftl: space + CHECK VERSION (15 files, mechanical). T2 penalty error: ListTooLong carries the team(s) + new key in
15 files + a test. T3 beep-test confirmation keys + confirmation.rs branch + tests. Then just check (heavy GO),
code-review, then a PO walk: Settings > App Options (CHECK VERSION), switch App Mode Hockey<->Beep Test, a 9th
penalty for one team, and an incomplete portal APPLY. Fit pictures for the new and longer strings (Xvfb driver, see
handover).
