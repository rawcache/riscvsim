addi a0, x0, 5
call double
add s0, a0, x0
ecall
double: add a0, a0, a0
ret
