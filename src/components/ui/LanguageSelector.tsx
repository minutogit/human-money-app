import { useState, useRef, useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import { Globe, ChevronDown, Check } from 'lucide-react';

interface LanguageSelectorProps {
    variant?: 'compact' | 'card' | 'select';
    dropdownPosition?: 'down' | 'up';
}

export function LanguageSelector({
    variant = 'compact',
    dropdownPosition = 'down',
}: LanguageSelectorProps) {
    const { t, i18n } = useTranslation();
    const [isOpen, setIsOpen] = useState(false);
    const dropdownRef = useRef<HTMLDivElement>(null);

    const languages = [
        { code: 'en', label: 'English', flag: '🇺🇸' },
        { code: 'de', label: 'Deutsch', flag: '🇩🇪' },
        { code: 'fr', label: 'Français', flag: '🇫🇷' },
        { code: 'es', label: 'Español', flag: '🇪🇸' },
        { code: 'it', label: 'Italiano', flag: '🇮🇹' },
    ];

    const currentLangCode = languages.some(l => l.code === i18n.language) ? i18n.language : 'en';
    const currentLang = languages.find(l => l.code === currentLangCode) || languages[0];

    useEffect(() => {
        if (!isOpen) return;

        function handleClickOutside(event: Event) {
            if (dropdownRef.current && !dropdownRef.current.contains(event.target as Node)) {
                setIsOpen(false);
            }
        }
        function handleKeyDown(event: KeyboardEvent) {
            if (event.key === 'Escape') {
                setIsOpen(false);
            }
        }
        document.addEventListener('pointerdown', handleClickOutside);
        document.addEventListener('mousedown', handleClickOutside);
        document.addEventListener('click', handleClickOutside);
        window.addEventListener('keydown', handleKeyDown);
        return () => {
            document.removeEventListener('pointerdown', handleClickOutside);
            document.removeEventListener('mousedown', handleClickOutside);
            document.removeEventListener('click', handleClickOutside);
            window.removeEventListener('keydown', handleKeyDown);
        };
    }, [isOpen]);

    const handleLanguageChange = (code: string) => {
        i18n.changeLanguage(code);
        localStorage.setItem('app_language', code);
        setIsOpen(false);
    };

    if (variant === 'select') {
        return (
            <select
                aria-label={t('settings.languageTitle')}
                data-testid="language-select"
                value={currentLangCode}
                onChange={(e) => handleLanguageChange(e.target.value)}
                className="h-9 px-3 bg-white border border-theme-subtle hover:border-theme-primary/40 rounded-xl text-xs font-bold text-theme-secondary outline-none focus:ring-2 focus:ring-theme-primary/20 cursor-pointer shrink-0"
            >
                {languages.map((lang) => (
                    <option key={lang.code} value={lang.code}>
                        {`${lang.flag} ${lang.label}`}
                    </option>
                ))}
            </select>
        );
    }

    if (variant === 'card') {
        return (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                {languages.map((lang) => {
                    const isSelected = currentLangCode === lang.code;
                    return (
                        <button
                            key={lang.code}
                            type="button"
                            onClick={() => handleLanguageChange(lang.code)}
                            className={`relative flex items-center gap-3 p-4 rounded-2xl border-2 transition-all cursor-pointer group text-left ${
                                isSelected 
                                    ? 'bg-theme-primary/5 border-theme-primary shadow-sm' 
                                    : 'bg-white border-theme-subtle hover:border-theme-primary/30'
                            }`}
                        >
                            <span className="text-2xl">{lang.flag}</span>
                            <span className={`text-sm font-black tracking-tight ${isSelected ? 'text-theme-primary' : 'text-theme-secondary'}`}>
                                {lang.label}
                            </span>
                            {isSelected && (
                                <div className="absolute top-3 right-3 text-theme-primary">
                                    <Check size={16} />
                                </div>
                            )}
                        </button>
                    );
                })}
            </div>
        );
    }

    // Default: 'compact' custom dropdown
    return (
        <div className="relative inline-block text-left" ref={dropdownRef}>
            <button
                type="button"
                onClick={() => setIsOpen(!isOpen)}
                aria-expanded={isOpen}
                aria-haspopup="listbox"
                aria-label={t('settings.languageTitle')}
                data-testid="language-selector-compact"
                className="flex items-center gap-1.5 px-2.5 py-1 bg-white/75 hover:bg-white border border-theme-subtle/80 hover:border-theme-primary/30 rounded-lg shadow-xs transition-all text-[11px] font-bold text-theme-light hover:text-theme-secondary cursor-pointer"
            >
                <Globe size={12} className="text-theme-primary" />
                <span>{currentLang.flag}</span>
                <span className="uppercase">{currentLang.code}</span>
                <ChevronDown size={11} className={`transition-transform duration-200 text-theme-light ${isOpen ? 'rotate-180' : ''}`} />
            </button>

            {isOpen && (
                <div
                    role="listbox"
                    aria-label={t('settings.languageTitle')}
                    data-testid="language-selector-menu"
                    className={`absolute right-0 w-40 rounded-xl bg-white border border-theme-subtle shadow-premium z-50 py-1 overflow-hidden animate-in fade-in duration-150 ${
                        dropdownPosition === 'up'
                            ? 'bottom-full mb-1.5 slide-in-from-bottom-2'
                            : 'mt-1.5 slide-in-from-top-2'
                    }`}
                >
                    {languages.map((lang) => {
                        const isSelected = currentLangCode === lang.code;
                        return (
                            <button
                                key={lang.code}
                                type="button"
                                role="option"
                                aria-selected={isSelected}
                                onClick={() => handleLanguageChange(lang.code)}
                                className={`w-full flex items-center justify-between px-4 py-2.5 text-left text-xs transition-colors hover:bg-theme-primary/5 cursor-pointer ${
                                    isSelected ? 'font-black text-theme-primary bg-theme-primary/5' : 'font-medium text-theme-secondary'
                                }`}
                            >
                                <div className="flex items-center gap-2">
                                    <span>{lang.flag}</span>
                                    <span>{lang.label}</span>
                                </div>
                                {isSelected && <Check size={12} className="text-theme-primary" />}
                            </button>
                        );
                    })}
                </div>
            )}
        </div>
    );
}
