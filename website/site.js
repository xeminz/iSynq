/* iSynq – Projektseite. Kein Tracking, keine externen Ressourcen. */
(function () {
  "use strict";
  var root = document.documentElement;
  root.classList.add("js");

  var reduce = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  function ready(fn) {
    if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", fn);
    else fn();
  }

  ready(function () {
    /* Mobiles Menü */
    var nav = document.querySelector(".nav");
    var toggle = document.querySelector(".nav-toggle");
    if (nav && toggle) {
      var setOpen = function (open) {
        nav.classList.toggle("open", open);
        toggle.setAttribute("aria-expanded", open ? "true" : "false");
        toggle.setAttribute("aria-label", open ? "Menü schließen" : "Menü öffnen");
      };
      toggle.addEventListener("click", function () {
        setOpen(!nav.classList.contains("open"));
      });
      nav.addEventListener("click", function (e) {
        if (e.target.closest && e.target.closest(".nav-links a")) setOpen(false);
      });
      document.addEventListener("keydown", function (e) {
        if (e.key === "Escape" && nav.classList.contains("open")) {
          setOpen(false);
          toggle.focus();
        }
      });
    }

    /* Einblenden beim Scrollen */
    var items = document.querySelectorAll(".reveal, .scene");
    if (reduce || !("IntersectionObserver" in window)) {
      items.forEach(function (el) {
        el.classList.add("in");
      });
    } else {
      var io = new IntersectionObserver(
        function (entries) {
          entries.forEach(function (en) {
            if (en.isIntersecting) {
              en.target.classList.add("in");
              io.unobserve(en.target);
            }
          });
        },
        { threshold: 0.12, rootMargin: "0px 0px -6% 0px" }
      );
      items.forEach(function (el) {
        io.observe(el);
      });
    }

    /* Kartenleiste */
    var car = document.querySelector("[data-carousel]");
    if (car) {
      var prev = document.querySelector("[data-car-prev]");
      var next = document.querySelector("[data-car-next]");
      var update = function () {
        var max = car.scrollWidth - car.clientWidth;
        if (prev) prev.disabled = car.scrollLeft <= 2;
        if (next) next.disabled = car.scrollLeft >= max - 2;
      };
      var step = function (dir) {
        var card = car.querySelector(".cd");
        var gap = parseFloat(getComputedStyle(car).columnGap) || 20;
        var w = card ? card.getBoundingClientRect().width + gap : car.clientWidth * 0.8;
        car.scrollBy({ left: dir * w, behavior: reduce ? "auto" : "smooth" });
      };
      if (prev) prev.addEventListener("click", function () { step(-1); });
      if (next) next.addEventListener("click", function () { step(1); });
      car.addEventListener("scroll", update, { passive: true });
      window.addEventListener("resize", update);
      update();
    }
  });
})();
