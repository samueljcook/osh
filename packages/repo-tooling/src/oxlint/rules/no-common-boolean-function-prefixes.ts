import { defineRule, type ESTree } from "@oxlint/plugins";
import { testInsideExternalDeclaration } from "./shared.ts";

export const RULE_NAME = "no-common-boolean-function-prefixes";

const MSG_ID = "reserved_boolean_prefix";
const BOOLEAN_VALUE_PREFIX = /^(?:is|are|has|should)[^a-z]/;

type NamedIdentifier =
	| ESTree.IdentifierName
	| ESTree.IdentifierReference
	| ESTree.BindingIdentifier
	| ESTree.LabelIdentifier
	| ESTree.TSIndexSignatureName
	| ESTree.TSThisParameter
	| ESTree.PrivateIdentifier;

type ObjectExpressionProperty = Extract<
	ESTree.ObjectExpression["properties"][number],
	{ readonly type: "Property" }
>;

function testForFunctionValue(node: ESTree.Expression | null): boolean {
	return (
		node?.type === "ArrowFunctionExpression" ||
		node?.type === "FunctionExpression" ||
		node?.type === "TSEmptyBodyFunctionExpression"
	);
}

export const rule = defineRule({
	meta: {
		type: "suggestion",
		docs: {
			description:
				"Reserve `is`, `are`, `has`, and `should` prefixes followed by a non-lowercase ASCII character for boolean values rather than functions.",
		},
		schema: [],
		messages: {
			[MSG_ID]:
				"Function `{{name}}` uses a prefix reserved for boolean values. Functions are themselves truthy, so omitting `()` would silently behave as true.",
		},
	},
	create(ctx) {
		function checkName(node: NamedIdentifier) {
			if (
				BOOLEAN_VALUE_PREFIX.test(node.name) &&
				!testInsideExternalDeclaration(node)
			) {
				ctx.report({
					node,
					messageId: MSG_ID,
					data: { name: node.name },
				});
			}
		}

		function checkPropertyName(key: ESTree.PropertyKey, computed: boolean) {
			if (
				!computed &&
				(key.type === "Identifier" || key.type === "PrivateIdentifier")
			) {
				checkName(key);
			}
		}

		function checkFunction(node: ESTree.Function) {
			if (node.id) {
				checkName(node.id);
			}
		}

		function checkMethod(node: ESTree.MethodDefinition) {
			if (node.kind === "method" && !node.override) {
				checkPropertyName(node.key, node.computed);
			}
		}

		function checkProperty(
			node: ESTree.PropertyDefinition | ESTree.AccessorProperty,
		) {
			if (node.override) {
				return;
			}
			if (
				testForFunctionValue(node.value) ||
				testForFunctionType(node.typeAnnotation?.typeAnnotation)
			) {
				checkPropertyName(node.key, node.computed);
			}
		}

		function testForFunctionType(type: ESTree.TSType | undefined): boolean {
			if (!type) {
				return false;
			}

			switch (type.type) {
				case "TSFunctionType":
				case "TSConstructorType":
					return true;
				case "TSParenthesizedType":
					return testForFunctionType(type.typeAnnotation);
				case "TSIntersectionType":
				case "TSUnionType":
					return type.types.some(testForFunctionType);
				default:
					return false;
			}
		}

		function checkIdentifierType(node: NamedIdentifier) {
			if (
				"typeAnnotation" in node &&
				testForFunctionType(node.typeAnnotation?.typeAnnotation)
			) {
				checkName(node);
			}
		}

		function checkObjectProperty(node: ObjectExpressionProperty) {
			if (
				node.kind === "init" &&
				(node.method || testForFunctionValue(node.value))
			) {
				checkPropertyName(node.key, node.computed);
			}
		}

		return {
			FunctionDeclaration: checkFunction,
			FunctionExpression: checkFunction,
			TSDeclareFunction: checkFunction,
			TSEmptyBodyFunctionExpression: checkFunction,
			Identifier: checkIdentifierType,
			VariableDeclarator(node) {
				if (
					node.id.type === "Identifier" &&
					testForFunctionValue(node.init) &&
					!testForFunctionType(node.id.typeAnnotation?.typeAnnotation)
				) {
					checkName(node.id);
				}
			},
			ObjectExpression(node) {
				for (const property of node.properties) {
					if (property.type === "Property") {
						checkObjectProperty(property);
					}
				}
			},
			MethodDefinition: checkMethod,
			TSAbstractMethodDefinition: checkMethod,
			PropertyDefinition: checkProperty,
			TSAbstractPropertyDefinition: checkProperty,
			AccessorProperty: checkProperty,
			TSAbstractAccessorProperty: checkProperty,
			TSMethodSignature(node) {
				if (node.kind === "method") {
					checkPropertyName(node.key, node.computed);
				}
			},
			TSPropertySignature(node) {
				if (testForFunctionType(node.typeAnnotation?.typeAnnotation)) {
					checkPropertyName(node.key, node.computed);
				}
			},
		};
	},
});
