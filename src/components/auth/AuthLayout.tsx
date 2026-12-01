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
    <div className="w-full min-h-full flex flex-col items-center justify-start py-3 pb-6 sm:py-6 px-3 sm:px-4 relative overflow-x-hidden">
      {/* Language Dropdown: flows above card on mobile, floats top-right on desktop */}
      <div className="w-full flex justify-end mb-2 sm:mb-0 sm:w-auto sm:absolute sm:top-4 sm:right-4 z-50 shrink-0">
        <LanguageSelector variant="compact" />
      </div>

      {/* Premium Background Elements */}
      <div className="pointer-events-none absolute top-0 left-1/4 w-96 h-96 bg-theme-primary/5 rounded-full blur-3xl -translate-y-1/2"></div>
      <div className="pointer-events-none absolute bottom-0 right-1/4 w-96 h-96 bg-theme-primary/5 rounded-full blur-3xl translate-y-1/2"></div>
      
      {/* Card Container */}
      <div className={`w-full ${maxWidth} my-auto bg-white/80 backdrop-blur-xl border border-theme-subtle rounded-[32px] sm:rounded-[48px] p-5 sm:p-10 sm:pb-12 shadow-premium-lg space-y-4 sm:space-y-8 relative animate-in fade-in zoom-in duration-700 ${className}`}>
        {/* Decorative Top Line */}
        <div className="absolute top-0 left-0 w-full h-1 bg-gradient-to-r from-transparent via-theme-primary/20 to-transparent"></div>
        
        {children}
      </div>
    </div>
  );
}
