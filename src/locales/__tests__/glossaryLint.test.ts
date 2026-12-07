import { describe, it, expect } from 'vitest';
import deJson from '../de.json';
import enJson from '../en.json';
import esJson from '../es.json';
import frJson from '../fr.json';
import itJson from '../it.json';

/**
 * Glossary Lint Test Suite (enforces docs/UX_GLOSSARY.md).
 *
 * Verifies that:
 * 1. German translations (de.json) do not contain forbidden jargon or superseded terminology
 *    (Sync-Ablage, Kontaktkarte, Marktplatz-Karte, Vertrauensdatei, .wot, Geldbörse, Wallet,
 *     did:key, DID, Hop/Hops, Betrugsmeldung, Feed, Listing).
 *    Allowlisted strictly to help.*.long or settings.advanced* where technical concepts are explained.
 * 2. Web of Trust / Contact keys (addressBook.*, wot.*, help.wot*, help.trustLevels*)
 *    do not contain "bürgen", "haften", "Bürge", "Bürgschaft", ensuring guarantee terminology
 *    is strictly reserved for Layer-1 voucher guarantors.
 * 3. English translations (en.json) also respect the core glossary rules.
 */

describe('UX Glossary Linting (docs/UX_GLOSSARY.md)', () => {
    const de = deJson as Record<string, string>;
    const en = enJson as Record<string, string>;

    const stripPlaceholders = (text: string): string =>
        text
            .replace(/\{\{[^}]+\}\}/g, '')
            .replace(/humoco-sync-(?:server|setup\.zip|update\.zip)/g, '')
            .replace(/humoco:\/\/[^\s)"']*/g, '');

    const isAllowlisted = (key: string): boolean => {
        // Only help.*.long, help.*.deepDive, settings.advanced*, and *.expert.* keys may use technical terms
        if (/^help\.[^.]+\.(long|deepDive)$/.test(key)) return true;
        if (/^settings\.advanced/.test(key)) return true;
        if (/\.expert(\.|$)/.test(key)) return true;
        return false;
    };

    const FORBIDDEN_DE_PATTERNS: Array<{ name: string; pattern: RegExp }> = [
        { name: 'Sync-Ablage', pattern: /Sync-Ablage/i },
        { name: 'Kontaktkarte', pattern: /Kontaktkarte/i },
        { name: 'Marktplatz-Karte', pattern: /Marktplatz-Karte/i },
        { name: 'Vertrauensdatei', pattern: /Vertrauensdatei/i },
        { name: '.wot', pattern: /\.wot/i },
        { name: 'Geldbörse', pattern: /Geldbörse/i },
        { name: 'Wallet', pattern: /\bWallet\b/i },
        { name: 'did:key', pattern: /did:key/i },
        { name: 'DID', pattern: /\bDIDs?\b/ },
        { name: 'Hop/Hops', pattern: /\bHops?\b/i },
        { name: 'Betrugsmeldung', pattern: /Betrugsmeldung/i },
        { name: 'Feed', pattern: /\bFeed\b/i },
        { name: 'Listing', pattern: /\bListing\b/i },
        { name: 'Server', pattern: /\bServer\w*/i },
        { name: 'Eingebucht', pattern: /\bEingebucht\b/i },
        { name: 'Sync-Helfer', pattern: /Sync-Helfer/i },
        { name: 'Ablage', pattern: /\bAblagen?\b/ },
        { name: 'HuMoCo', pattern: /\bHuMoCo\b/i },
        { name: 'Layer 1/2', pattern: /Layer[\s-]*[12]\b/i },
        { name: 'L1/L2', pattern: /\bL[12]\b/ },
        { name: 'SST', pattern: /(?<![a-zA-ZäöüÄÖÜß])SST(?:-?V[45])?(?![a-zA-ZäöüÄÖÜß])/i },
        { name: 'Manifest', pattern: /\bManifest\w*/i },
        { name: 'Lock-Server', pattern: /Lock-Server/i },
        { name: 'Sync-Lock', pattern: /Sync-Lock/i },
        { name: 'Quorum', pattern: /\bQuorum\b/i },
        { name: 'N=0', pattern: /\bN\s*=\s*0\b/ },
        { name: 'BIP39', pattern: /\bBIP39\b/i },
        { name: 'ISO 5218', pattern: /ISO\s*5218/i },
        { name: 'Daten-Blobs', pattern: /Daten-Blobs/i },
        { name: 'Sicherheitsintegritätsdatensatz', pattern: /Sicherheitsintegritätsdatensatz/i },
        { name: 'Ausgaberäume', pattern: /Ausgaberäume/i },
        { name: 'Known Offender', pattern: /Known\s+Offender/i },
        { name: 'quarantänisiert', pattern: /quarantänisiert\w*/i },
        { name: 'Notfallzettel/Notfallblatt', pattern: /\b(Notfallzettel|Notfallblatt)\b/i },
        { name: 'Online-Schutzdienst', pattern: /Online-Schutzdienst\w*/i },
    ];

    const WOT_KEY_PREFIXES = ['addressBook.', 'contacts.', 'wot.', 'help.wot', 'help.trustLevels'];
    const WOT_FORBIDDEN_DE_PATTERN = /\b(bürg\w*|buerg\w*|haft\w*)\b/i;

    it('ensures de.json contains no forbidden terms in standard keys', () => {
        const violations: Array<{ key: string; term: string; text: string }> = [];

        for (const [key, value] of Object.entries(de)) {
            if (typeof value !== 'string') continue;
            if (isAllowlisted(key)) continue;

            const cleanText = stripPlaceholders(value);
            for (const { name, pattern } of FORBIDDEN_DE_PATTERNS) {
                if (pattern.test(cleanText)) {
                    violations.push({ key, term: name, text: value });
                }
            }
        }

        expect(
            violations,
            `Found ${violations.length} forbidden glossary term(s) in de.json:\n${violations
                .map((v) => `  - [${v.term}] ${v.key}: "${v.text}"`)
                .join('\n')}`
        ).toEqual([]);
    });

    it('ensures Web of Trust & Contact keys never use "bürgen" or "haften"', () => {
        const violations: Array<{ key: string; text: string }> = [];

        for (const [key, value] of Object.entries(de)) {
            if (typeof value !== 'string') continue;

            const isWotKey = WOT_KEY_PREFIXES.some((prefix) => key.startsWith(prefix));
            if (!isWotKey) continue;

            const cleanText = stripPlaceholders(value);
            if (WOT_FORBIDDEN_DE_PATTERN.test(cleanText)) {
                violations.push({ key, text: value });
            }
        }

        expect(
            violations,
            `Found ${violations.length} WoT/Contact key(s) using guarantor terminology (bürgen/haften):\n${violations
                .map((v) => `  - ${v.key}: "${v.text}"`)
                .join('\n')}`
        ).toEqual([]);
    });

    it('ensures en.json respects core terminology without forbidden jargon', () => {
        const violations: Array<{ key: string; term: string; text: string }> = [];

        const EN_FORBIDDEN_PATTERNS: Array<{ name: string; pattern: RegExp }> = [
            { name: 'did:key', pattern: /did:key/i },
            { name: 'DID', pattern: /\bDIDs?\b/ },
            { name: 'Hop/Hops', pattern: /\bHops?\b/i },
            { name: 'Wallet', pattern: /\bWallet\b/i },
            { name: 'Listing', pattern: /\bListing\b/i },
            { name: '.wot', pattern: /\.wot/i },
            { name: 'HuMoCo', pattern: /\bHuMoCo\b/i },
            { name: 'Layer 1/2', pattern: /Layer[\s-]*[12]\b/i },
            { name: 'L1/L2', pattern: /\bL[12]\b/ },
            { name: 'SST', pattern: /(?<![a-zA-ZäöüÄÖÜß])SST(?:-?V[45])?(?![a-zA-ZäöüÄÖÜß])/i },
            { name: 'Manifest', pattern: /\bManifest\w*/i },
            { name: 'Sync-Lock', pattern: /Sync-Lock/i },
            { name: 'Lock server', pattern: /Lock[\s-]servers?/i },
            { name: 'Quorum', pattern: /\bQuorum\b/i },
            { name: 'N=0', pattern: /\bN\s*=\s*0\b/ },
            { name: 'BIP39', pattern: /\bBIP39\b/i },
            { name: 'ISO 5218', pattern: /ISO\s*5218/i },
            { name: 'Known Offender', pattern: /Known\s+Offender/i },
            { name: 'Booked', pattern: /\bBooked\b/i },
        ];

        for (const [key, value] of Object.entries(en)) {
            if (typeof value !== 'string') continue;
            if (isAllowlisted(key)) continue;

            const cleanText = stripPlaceholders(value);
            for (const { name, pattern } of EN_FORBIDDEN_PATTERNS) {
                if (pattern.test(cleanText)) {
                    violations.push({ key, term: name, text: value });
                }
            }
        }

        expect(
            violations,
            `Found ${violations.length} forbidden term(s) in en.json:\n${violations
                .map((v) => `  - [${v.term}] ${v.key}: "${v.text}"`)
                .join('\n')}`
        ).toEqual([]);
    });

    it('ensures allowlist keys only apply to valid technical explanation paths', () => {
        const allowlistedKeys = Object.keys(de).filter(isAllowlisted);
        expect(allowlistedKeys.length).toBeGreaterThan(10);

        // Simple-mode help titles/short hints must NEVER be allowlisted
        const forbiddenHelpAllowlisted = allowlistedKeys.filter((k) =>
            /^help\.[^.]+\.(title|short)$/.test(k)
        );
        expect(forbiddenHelpAllowlisted).toEqual([]);

        // Every allowlisted DE key must also exist cleanly as a string in EN
        const missingEnAllowlisted = allowlistedKeys.filter((k) => typeof en[k] !== 'string');
        expect(missingEnAllowlisted).toEqual([]);

        // Concrete positive & negative allowlist matcher boundaries
        expect(isAllowlisted('help.benutzerId.long')).toBe(true);
        expect(isAllowlisted('help.benutzerId.deepDive')).toBe(true);
        expect(isAllowlisted('settings.advancedTitle')).toBe(true);
        expect(isAllowlisted('section.expert.hint')).toBe(true);
        expect(isAllowlisted('help.benutzerId.title')).toBe(false);
        expect(isAllowlisted('help.benutzerId.short')).toBe(false);
        expect(isAllowlisted('settings.backup')).toBe(false);
        expect(isAllowlisted('section.expertise')).toBe(false);
    });

    it('detects forbidden terms and guarantor terms if injected into test fixtures', () => {
        const sampleViolations = [
            'Sync-Ablage einrichten',
            'Hier ist deine neue Kontaktkarte',
            'Importiere die Vertrauensdatei jetzt',
            'Öffne die .wot Datei',
            'Guthaben in der Geldbörse',
            'Dein Wallet ist gesperrt',
            'did:key:z6MkuSLm... anzeigen',
            'Nutzer DID kopieren',
            'Erreiche Kontakte über 2 Hops',
            'Neue Betrugsmeldung eingegangen',
            'Pinnwand Feed aktualisieren',
            'Neues Listing anlegen',
            'Sync-Server verbinden',
            'Zahlung beim Empfänger eingebucht',
            'Dein Sync-Helfer ist offline',
            'In Ablage hinterlegen',
            'HuMoCo App öffnen',
            'Schutz über Layer 2 und L1',
            'SST-V4 Konflikt vermeiden',
            'Signiertes Manifest prüfen',
            'Lock-Server nicht erreichbar',
            'Sync-Lock aktiv',
            'Quorum nicht erreicht',
            'Reiner Offline-Modus (N = 0)',
            'BIP39-Passphrase eingeben',
            'Gemäß ISO 5218 erforderlich',
            'Backup enthält 3 Daten-Blobs',
            'Fehlender Sicherheitsintegritätsdatensatz',
            'Überträgt die aktiven Ausgaberäume',
            'Als Known Offender markiert',
            'Quarantänisierte Gutscheine',
            'Notfallblatt ausdrucken',
            'Online-Schutzdienst erreichbar',
        ];

        for (const sample of sampleViolations) {
            const hasMatch = FORBIDDEN_DE_PATTERNS.some(({ pattern }) => pattern.test(sample));
            expect(hasMatch, `Sample should have been detected as forbidden: "${sample}"`).toBe(true);
        }

        const wotSamples = [
            'Ich bürge für diesen Kontakt',
            'Bürgschaft für Alice übernehmen',
            'Haftung im Vertrauensnetzwerk',
            'Du haftest bei Betrug',
        ];

        for (const sample of wotSamples) {
            expect(
                WOT_FORBIDDEN_DE_PATTERN.test(sample),
                `Sample should have triggered WoT guarantor prohibition: "${sample}"`
            ).toBe(true);
        }
    });

    it('ensures all 5 locales contain zero stale ReceiveOnly / Kassenmodus / 14-of-20 terminology (F1)', () => {
        const allLocales: Array<[string, Record<string, string>]> = [
            ['de', de],
            ['en', en],
            ['es', esJson as Record<string, string>],
            ['fr', frJson as Record<string, string>],
            ['it', itJson as Record<string, string>],
        ];
        const stalePatterns: Array<{ name: string; pattern: RegExp }> = [
            { name: 'Kassenmodus', pattern: /\bKassenmodus\b/i },
            { name: 'nur Empfang', pattern: /\bnur Empfang\b/i },
            { name: 'ReceiveOnly', pattern: /\bReceiveOnly\b/i },
            { name: 'Cashier Mode', pattern: /\bCashier\s+Mode\b/i },
            { name: 'receive only', pattern: /\breceive\s+only\b/i },
            { name: 'modo caja', pattern: /\bmodo\s+caja\b/i },
            { name: 'mode caisse', pattern: /\bmode\s+caisse\b/i },
            { name: 'modalità cassa', pattern: /\bmodalità\s+cassa\b/i },
            { name: '14/20', pattern: /14\/20/ },
            { name: '14 von 20', pattern: /14\s+von\s+20/i },
            { name: '14 of 20', pattern: /14\s+of\s+20/i },
            { name: 'Layer-2-Knoten', pattern: /Layer-2-Knoten/i },
            { name: 'Layer 2 nodes', pattern: /Layer 2 nodes/i },
            { name: 'nodos activos de Capa 2', pattern: /nodos activos de Capa 2/i },
            { name: 'nœuds actifs de Couche 2', pattern: /nœuds actifs de Couche 2/i },
            { name: 'nodi attivi di Livello 2', pattern: /nodi attivi di Livello 2/i },
            { name: 'SST-V4', pattern: /SST[\s-]*V4/i },
        ];

        const violations: string[] = [];
        for (const [lang, obj] of allLocales) {
            for (const [key, value] of Object.entries(obj)) {
                if (typeof value !== 'string') continue;
                for (const { name, pattern } of stalePatterns) {
                    if (pattern.test(value)) {
                        violations.push(`[${lang}] (${name}) ${key}: "${value}"`);
                    }
                }
            }
        }

        expect(violations).toEqual([]);
    });

    it('F3: ensures es/fr/it contain zero untranslated English strings outside explicit per-language cognate allowlists', () => {
        const PROPER_NOUN_OR_COGNATE_ALLOWLIST = new Set([
            'common.appName',
            'common.logo',
            'common.noticeSignaturesPart',
            'common.protocolVersion',
            'common.supportTitle',
            'common.version',
            'conflict.errorPrefix',
            'marketplace.counterTotal',
            'marketplace.priceChipFreetaler',
            'marketplace.priceChipMinuto',
            'profile.emailPlaceholder',
            'profile.gpsButton',
            'profile.phonePlaceholder',
            'profile.pictureUrlPlaceholder',
            'profile.websitePlaceholder',
            'settings.serverUrlPlaceholder',
            'transfer.pillars.l1FormatOnly',
            'transfer.receiveSuccess.countableItem',
            'voucher.hint.connectorComma',
        ]);

        const COGNATES_BY_LANG: Record<'es' | 'fr' | 'it', Set<string>> = {
            es: new Set([
                'common.error',
                'common.no',
                'common.uiModeSimple',
                'contacts.syncDeleteCancelBtn',
                'profile.errorPrefix',
                'standards.divisibleLabel',
                'voucher.divisibleLabel',
                'voucher.mode.real',
            ]),
            fr: new Set([
                'backup.standards',
                'common.description',
                'common.ok',
                'common.uiModeSimple',
                'contacts.addShortBtn',
                'contacts.defaultContactName',
                'contacts.notes',
                'history.date',
                'marketplace.adTextLabel',
                'marketplace.optionsBtn',
                'messages.filterContacts',
                'messages.messageContactBtn',
                'messages.title',
                'settings.l2ModeSourcePublic',
                'settings.privacyModePublic',
                'sidebar.messages',
                'standards.divisibleLabel',
                'transfer.public',
                'transfer.receiveSuccess.note',
                'transfer.roundUpExactLabel',
                'voucher.divisibleLabel',
                'voucher.filter.byMode',
                'voucher.mode.test',
                'voucher.signatures',
                'voucher.signaturesHeader',
                'voucher.standardLabel',
            ]),
            it: new Set([
                'auth.password',
                'common.no',
                'common.ok',
                'contacts.syncDeleteCancelBtn',
                'standards.password',
                'transfer.l2.statusOffline',
                'voucher.mode.test',
                'voucher.standardLabel',
            ]),
        };

        const secondaryLocales: Array<['es' | 'fr' | 'it', Record<string, string>]> = [
            ['es', esJson as Record<string, string>],
            ['fr', frJson as Record<string, string>],
            ['it', itJson as Record<string, string>],
        ];
        const untranslated: string[] = [];

        for (const [key, enVal] of Object.entries(en)) {
            if (typeof enVal !== 'string' || enVal.length === 0) continue;
            if (PROPER_NOUN_OR_COGNATE_ALLOWLIST.has(key)) continue;
            for (const [lang, locObj] of secondaryLocales) {
                if (COGNATES_BY_LANG[lang].has(key)) continue;
                if (locObj[key] === enVal) {
                    untranslated.push(`[${lang}] ${key}: "${enVal}"`);
                }
            }
        }

        expect(untranslated).toEqual([]);
    });

    it('F3: ensures es/fr/it respect UX glossary, localized wallet/hop prohibitions, and Italian WoT guarantor prohibition', () => {
        const FORBIDDEN_INTL_PATTERNS: Array<{ name: string; pattern: RegExp }> = [
            { name: 'did:key', pattern: /did:key/i },
            { name: 'DID', pattern: /\bDIDs?\b/ },
            { name: 'Hop/Hops', pattern: /\bHops?\b/i },
            { name: 'Wallet', pattern: /\bWallet\b/i },
            { name: 'Listing', pattern: /\bListing\b/i },
            { name: '.wot', pattern: /\.wot/i },
            { name: 'HuMoCo', pattern: /\bHuMoCo\b/i },
            { name: 'SST', pattern: /(?<![\p{L}])SST(?:-?V[45])?(?![\p{L}])/iu },
            { name: 'BIP39', pattern: /\bBIP39\b/i },
            { name: 'ISO 5218', pattern: /ISO\s*5218/i },
            { name: 'Sync-Lock', pattern: /Sync-Lock/i },
            { name: 'N=0', pattern: /\bN\s*=\s*0\b/ },
            { name: 'Known Offender', pattern: /Known\s+Offender/i },
        ];

        const FORBIDDEN_BY_LANG: Record<'es' | 'fr' | 'it', Array<{ name: string; pattern: RegExp }>> = {
            es: [
                { name: 'billetera/monedero/cartera', pattern: /\b(billetera|monedero|cartera)\b/i },
                { name: 'salto/saltos', pattern: /\bsaltos?\b/i },
            ],
            fr: [
                { name: 'portefeuille', pattern: /\bportefeuille\b/i },
                { name: 'saut/sauts', pattern: /\bsauts?\b/i },
            ],
            it: [
                { name: 'portafoglio', pattern: /\bportafoglio\b/i },
                { name: 'salto/salti', pattern: /\bsalt[oi]\b/i },
            ],
        };

        const secondaryLocales: Array<['es' | 'fr' | 'it', Record<string, string>]> = [
            ['es', esJson as Record<string, string>],
            ['fr', frJson as Record<string, string>],
            ['it', itJson as Record<string, string>],
        ];
        const violations: string[] = [];

        for (const [lang, locObj] of secondaryLocales) {
            const patterns = [...FORBIDDEN_INTL_PATTERNS, ...FORBIDDEN_BY_LANG[lang]];
            for (const [key, value] of Object.entries(locObj)) {
                if (typeof value !== 'string') continue;
                const cleanText = stripPlaceholders(value);
                if (lang === 'it' && WOT_KEY_PREFIXES.some((prefix) => key.startsWith(prefix))) {
                    if (/\bgarant\w*\b/i.test(cleanText)) {
                        violations.push(`[it] (WoT guarantor term) ${key}: "${value}"`);
                    }
                }
                if (isAllowlisted(key)) continue;
                for (const { name, pattern } of patterns) {
                    if (pattern.test(cleanText)) {
                        violations.push(`[${lang}] (${name}) ${key}: "${value}"`);
                    }
                }
            }
        }

        expect(violations).toEqual([]);
    });
});
