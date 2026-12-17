-- dhcp: servitor odnowienia dzierżawy DHCP.
-- Wchodzi w zasięg, gdy PID 1 weźmie dzierżawę (KARMAZYN_NET=dhcp, net dhcp).
-- Po T1 dzierżawy PID 1 budzi go przez T; krok woła prymityw nośnika
-- karmazyn.net.odnow(): nil = jeszcze nie czas, napis = odnowiona, błąd =
-- serwer milczy. Udane odnowienie grzeje (praca), nieudane nie — servitor
-- stygnie, a PID 1 budzi go znowu, gdy zaśnie. `servitor down dhcp` wyłącza
-- odnawianie do następnej dzierżawy.
local net = karmazyn.net
if not (net and net.odnow) then
  return nil
end
local ok, wynik = pcall(net.odnow)
if not ok then
  print('odnowienie nieudane: ' .. tostring(wynik))
  return nil
end
if wynik then
  print(wynik)
  return true
end
return nil
