import React from "react";
import { LanguageSelector } from "../ui/LanguageSelector";

interface AuthLayoutProps {
  children: React.ReactNode;
  maxWidth?: string;
  className?: string;
}

/**
 * Shared layout for all unauthenticated screens (Login, Recovery, Profile Creation).
 * Provides a consistent background, responsive padding, and premium card styling.
 */
export function AuthLayout({ 
  children, 
  maxWidth = "max-w-2xl", 
  className = "" 
}: AuthLayoutProps) {
  return (
    <div className="w-full grow shrink-0 flex flex-col items-center justify-center py-3 sm:py-5 px-3 sm:px-4 relative">
      {/* Premium Background Elements clipped strictly inside container so bottom blur never inflates scroll height */}
      <div aria-hidden="true" data-testid="auth-bg-decor" className="pointer-events-none absolute inset-0 overflow-hidden">
        <div className="absolute top-0 left-1/4 w-96 h-96 bg-theme-primary/5 rounded-full blur-3xl -translate-y-1/2"></div>
        <div className="absolute bottom-0 right-1/4 w-96 h-96 bg-theme-primary/5 rounded-full blur-3xl translate-y-1/2"></div>
      </div>
      
      {/* Card Container */}
      <div className={`w-full ${maxWidth} bg-white/80 backdrop-blur-xl border border-theme-subtle rounded-[32px] sm:rounded-[48px] p-5 sm:p-10 sm:pb-12 shadow-premium-lg space-y-4 sm:space-y-8 relative animate-in fade-in zoom-in duration-700 ${className}`}>
        {/* Decorative Top Line */}
        <div className="absolute top-0 left-0 w-full h-1 bg-gradient-to-r from-transparent via-theme-primary/20 to-transparent"></div>
        
        {children}
      </div>

      {/* Compact Language Dropdown tucked directly below the card */}
      <div className={`w-full ${maxWidth} flex justify-end mt-2.5 relative z-30 shrink-0`}>
        <LanguageSelector variant="compact" dropdownPosition="up" />
      </div>
    </div>
  );
}
